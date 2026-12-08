use crate::error::ActionError;
use crate::ids::{ActionItemId, ProjectId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
    Info,
}

impl Severity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Severity::Critical => "critical",
            Severity::High => "high",
            Severity::Medium => "medium",
            Severity::Low => "low",
            Severity::Info => "info",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "critical" => Some(Self::Critical),
            "high" => Some(Self::High),
            "medium" => Some(Self::Medium),
            "low" => Some(Self::Low),
            "info" => Some(Self::Info),
            _ => None,
        }
    }

    pub fn rank(&self) -> u8 {
        match self {
            Severity::Critical => 0,
            Severity::High => 1,
            Severity::Medium => 2,
            Severity::Low => 3,
            Severity::Info => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus {
    Open,
    Acknowledged,
    InProgress,
    Resolved,
    Dismissed,
}

impl ActionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ActionStatus::Open => "open",
            ActionStatus::Acknowledged => "acknowledged",
            ActionStatus::InProgress => "in_progress",
            ActionStatus::Resolved => "resolved",
            ActionStatus::Dismissed => "dismissed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "open" => Some(Self::Open),
            "acknowledged" => Some(Self::Acknowledged),
            "in_progress" => Some(Self::InProgress),
            "resolved" => Some(Self::Resolved),
            "dismissed" => Some(Self::Dismissed),
            _ => None,
        }
    }

    pub fn is_closed(&self) -> bool {
        matches!(self, ActionStatus::Resolved | ActionStatus::Dismissed)
    }

    pub fn can_transition_to(&self, next: ActionStatus) -> bool {
        use ActionStatus::*;
        match (self, next) {
            (a, b) if *a == b => false,
            (Open, Acknowledged | InProgress | Resolved | Dismissed) => true,
            (Acknowledged, InProgress | Resolved | Dismissed | Open) => true,
            (InProgress, Resolved | Dismissed | Acknowledged) => true,
            (Resolved | Dismissed, Open) => true,
            _ => false,
        }
    }
}

/// Parsed attention-queue query. Supports `status:`, `project:`, `severity:`,
/// `source:` (prefix), `assigned:` and free text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActionFilter {
    pub status: Option<ActionStatus>,
    pub project: Option<String>,
    pub severity: Option<Severity>,
    pub source_prefix: Option<String>,
    pub assigned_to: Option<String>,
    pub text: Option<String>,
}

impl ActionFilter {
    pub fn parse(query: &str) -> Self {
        let mut filter = Self::default();
        for token in query.split_whitespace() {
            let mut consumed = false;
            if let Some((key, value)) = token.split_once(':') {
                match key.to_ascii_lowercase().as_str() {
                    "status" => {
                        filter.status = ActionStatus::parse(value);
                        consumed = true;
                    }
                    "project" => {
                        filter.project = Some(value.to_string());
                        consumed = true;
                    }
                    "severity" => {
                        filter.severity = Severity::parse(value);
                        consumed = true;
                    }
                    "source" => {
                        filter.source_prefix = Some(value.to_string());
                        consumed = true;
                    }
                    "assigned" => {
                        filter.assigned_to = Some(value.to_string());
                        consumed = true;
                    }
                    _ => {}
                }
            }
            if !consumed {
                match &mut filter.text {
                    Some(text) => {
                        text.push(' ');
                        text.push_str(token);
                    }
                    None => filter.text = Some(token.to_string()),
                }
            }
        }
        filter
    }

    pub fn matches(&self, action: &ActionItem) -> bool {
        self.status
            .map(|status| action.status == status)
            .unwrap_or(true)
            && self
                .project
                .as_deref()
                .map(|project| action.project_id.as_str() == project)
                .unwrap_or(true)
            && self
                .severity
                .map(|severity| action.severity == severity)
                .unwrap_or(true)
            && self
                .source_prefix
                .as_deref()
                .map(|prefix| action.source.starts_with(prefix))
                .unwrap_or(true)
            && self
                .assigned_to
                .as_deref()
                .map(|assigned| action.assigned_to.as_deref() == Some(assigned))
                .unwrap_or(true)
            && self
                .text
                .as_deref()
                .map(|text| {
                    format!("{} {} {}", action.title, action.detail, action.source)
                        .to_ascii_lowercase()
                        .contains(&text.to_ascii_lowercase())
                })
                .unwrap_or(true)
    }
}

/// A unit of work requiring operator attention, shared by both operators.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionItem {
    pub id: ActionItemId,
    pub project_id: ProjectId,
    pub title: String,
    pub detail: String,
    /// Stable source key such as `github:check_failed:owner/repo#42`.
    pub source: String,
    pub severity: Severity,
    pub status: ActionStatus,
    pub assigned_to: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ActionItem {
    pub fn new(
        id: ActionItemId,
        project_id: ProjectId,
        title: impl Into<String>,
        source: impl Into<String>,
        severity: Severity,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            id,
            project_id,
            title: title.into(),
            detail: String::new(),
            source: source.into(),
            severity,
            status: ActionStatus::Open,
            assigned_to: None,
            created_at: now,
            updated_at: now,
        }
    }

    /// Deduplication key: repeated unresolved failures for the same source
    /// must not create a stream of duplicate queue items.
    pub fn dedupe_key(&self) -> String {
        format!("{}:{}", self.project_id, self.source)
    }

    pub fn apply_status(
        &mut self,
        next: ActionStatus,
        now: DateTime<Utc>,
    ) -> Result<(), ActionError> {
        if self.status == next {
            return Err(ActionError::NoChange(next.as_str().to_string()));
        }
        if !self.status.can_transition_to(next) {
            return Err(ActionError::InvalidTransition {
                from: self.status.as_str().to_string(),
                to: next.as_str().to_string(),
            });
        }
        self.status = next;
        self.updated_at = now;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_items_are_deduplicated_by_project_and_source() {
        let now = Utc::now();
        let project = ProjectId::new("proj-1").unwrap();
        let a = ActionItem::new(
            ActionItemId::new("act-1").unwrap(),
            project.clone(),
            "CI failed",
            "github:check_failed:repo#42",
            Severity::High,
            now,
        );
        let b = ActionItem::new(
            ActionItemId::new("act-2").unwrap(),
            project,
            "CI failed again",
            "github:check_failed:repo#42",
            Severity::High,
            now,
        );
        assert_eq!(a.dedupe_key(), b.dedupe_key());
    }

    #[test]
    fn action_filters_parse_query_syntax_and_match() {
        let now = Utc::now();
        let action = ActionItem::new(
            ActionItemId::new("act-1").unwrap(),
            ProjectId::new("proj-1").unwrap(),
            "Review PR #12",
            "github:pr_review:acme/demo#12",
            Severity::High,
            now,
        );
        let filter = ActionFilter::parse("status:open severity:high project:proj-1 review");
        assert_eq!(filter.status, Some(ActionStatus::Open));
        assert_eq!(filter.severity, Some(Severity::High));
        assert_eq!(filter.project.as_deref(), Some("proj-1"));
        assert_eq!(filter.text.as_deref(), Some("review"));
        assert!(filter.matches(&action));

        assert!(!ActionFilter::parse("severity:low").matches(&action));
        assert!(!ActionFilter::parse("project:proj-2").matches(&action));
        assert!(ActionFilter::parse("source:github:pr_review").matches(&action));
        assert!(!ActionFilter::parse("source:github:check").matches(&action));
    }

    #[test]
    fn status_transitions_are_validated() {
        let now = Utc::now();
        let mut item = ActionItem::new(
            ActionItemId::new("act-1").unwrap(),
            ProjectId::new("proj-1").unwrap(),
            "Review PR",
            "github:pr:1",
            Severity::Medium,
            now,
        );
        item.apply_status(ActionStatus::Acknowledged, now).unwrap();
        item.apply_status(ActionStatus::Resolved, now).unwrap();
        assert!(item.status.is_closed());
        item.apply_status(ActionStatus::Open, now).unwrap();
        assert_eq!(item.status, ActionStatus::Open);
    }
}
