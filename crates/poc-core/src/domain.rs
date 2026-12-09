use crate::actors::Actor;
use crate::error::ValidationError;
use crate::ids::{MilestoneId, NoteId, ProjectId, RepositoryId, StudentId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

fn validate_required(field: &'static str, value: &str, max: usize) -> Result<(), ValidationError> {
    if value.trim().is_empty() {
        return Err(ValidationError::Empty { field });
    }
    if value.chars().count() > max {
        return Err(ValidationError::TooLong { field, max });
    }
    Ok(())
}

/// Project lifecycle states suggested by the PRD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    NotStarted,
    Setup,
    InDevelopment,
    InReview,
    Blocked,
    ReadyForVerification,
    Verified,
    Submitted,
    Archived,
}

impl ProjectStatus {
    pub const ALL: [ProjectStatus; 9] = [
        ProjectStatus::NotStarted,
        ProjectStatus::Setup,
        ProjectStatus::InDevelopment,
        ProjectStatus::InReview,
        ProjectStatus::Blocked,
        ProjectStatus::ReadyForVerification,
        ProjectStatus::Verified,
        ProjectStatus::Submitted,
        ProjectStatus::Archived,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            ProjectStatus::NotStarted => "not_started",
            ProjectStatus::Setup => "setup",
            ProjectStatus::InDevelopment => "in_development",
            ProjectStatus::InReview => "in_review",
            ProjectStatus::Blocked => "blocked",
            ProjectStatus::ReadyForVerification => "ready_for_verification",
            ProjectStatus::Verified => "verified",
            ProjectStatus::Submitted => "submitted",
            ProjectStatus::Archived => "archived",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|status| status.as_str() == value)
    }

    /// Archived is terminal; everything else may move freely, but every
    /// change is recorded with an actor.
    pub fn can_transition_to(&self, next: ProjectStatus) -> bool {
        if *self == ProjectStatus::Archived {
            return next == ProjectStatus::Archived;
        }
        true
    }
}

impl std::fmt::Display for ProjectStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GithubAuthorizationState {
    #[default]
    NotConfigured,
    Pending,
    Authorized,
    Expired,
    Revoked,
    Error,
}

impl GithubAuthorizationState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NotConfigured => "not_configured",
            Self::Pending => "pending",
            Self::Authorized => "authorized",
            Self::Expired => "expired",
            Self::Revoked => "revoked",
            Self::Error => "error",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "not_configured" => Some(Self::NotConfigured),
            "pending" => Some(Self::Pending),
            "authorized" => Some(Self::Authorized),
            "expired" => Some(Self::Expired),
            "revoked" => Some(Self::Revoked),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
}

impl std::fmt::Display for GithubAuthorizationState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A student is an internal reference, not an application account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Student {
    pub id: StudentId,
    pub display_name: String,
    pub alias: Option<String>,
    pub contact_ref: Option<String>,
    /// Optional intake/consent state from an operator-approved CSV import.
    #[serde(default)]
    pub intake_status: Option<String>,
    pub notes: String,
    pub archived: bool,
    /// Mutable GitHub display handle. Never the external identity key.
    pub github_username: Option<String>,
    /// Immutable numeric GitHub account id, stored as text.
    pub github_account_id: Option<String>,
    pub github_profile_url: Option<String>,
    pub github_authorization_state: GithubAuthorizationState,
    pub github_last_checked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Student {
    pub fn new(id: StudentId, display_name: impl Into<String>, now: DateTime<Utc>) -> Self {
        Self {
            id,
            display_name: display_name.into(),
            alias: None,
            contact_ref: None,
            intake_status: None,
            notes: String::new(),
            archived: false,
            github_username: None,
            github_account_id: None,
            github_profile_url: None,
            github_authorization_state: GithubAuthorizationState::NotConfigured,
            github_last_checked_at: None,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_required("student.display_name", &self.display_name, 200)?;
        if let Some(account_id) = &self.github_account_id {
            if account_id.is_empty()
                || account_id.len() > 32
                || !account_id.chars().all(|c| c.is_ascii_digit())
            {
                return Err(ValidationError::Invalid {
                    field: "student.github_account_id",
                    value: account_id.clone(),
                });
            }
        }
        if let Some(username) = &self.github_username {
            if username.is_empty()
                || username.len() > 39
                || !username
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                return Err(ValidationError::Invalid {
                    field: "student.github_username",
                    value: username.clone(),
                });
            }
        }
        for (field, value) in [
            ("student.alias", self.alias.as_deref()),
            ("student.contact_ref", self.contact_ref.as_deref()),
            ("student.intake_status", self.intake_status.as_deref()),
        ] {
            if let Some(value) = value {
                let max = if field == "student.intake_status" {
                    100
                } else {
                    500
                };
                if value.chars().count() > max {
                    return Err(ValidationError::TooLong { field, max });
                }
            }
        }
        if self.notes.chars().count() > 100_000 {
            return Err(ValidationError::TooLong {
                field: "student.notes",
                max: 100_000,
            });
        }
        Ok(())
    }
}

/// A repository attached to a project. Only provider metadata lives here;
/// credentials are kept in the credential store and referenced by id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryLink {
    pub id: RepositoryId,
    pub project_id: ProjectId,
    pub provider: String,
    pub owner: String,
    pub name: String,
    pub url: Option<String>,
    pub default_branch: Option<String>,
    /// Reference to a stored GitHub identity; never a token.
    pub identity_ref: Option<String>,
    pub archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl RepositoryLink {
    pub fn new(
        id: RepositoryId,
        project_id: ProjectId,
        owner: impl Into<String>,
        name: impl Into<String>,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            id,
            project_id,
            provider: "github".to_string(),
            owner: owner.into(),
            name: name.into(),
            url: None,
            default_branch: None,
            identity_ref: None,
            archived: false,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_required("repository.owner", &self.owner, 200)?;
        validate_required("repository.name", &self.name, 200)?;
        Ok(())
    }
}

/// A central project record with a stable internal id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub description: String,
    pub status: ProjectStatus,
    pub owner_id: Option<String>,
    pub reviewer_id: Option<String>,
    pub student_ids: Vec<StudentId>,
    pub tech_stack: Vec<String>,
    pub notes: String,
    pub archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Project {
    pub fn new(id: ProjectId, name: impl Into<String>, now: DateTime<Utc>) -> Self {
        Self {
            id,
            name: name.into(),
            description: String::new(),
            status: ProjectStatus::NotStarted,
            owner_id: None,
            reviewer_id: None,
            student_ids: Vec::new(),
            tech_stack: Vec::new(),
            notes: String::new(),
            archived: false,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_required("project.name", &self.name, 200)?;
        if self.description.chars().count() > 20_000 {
            return Err(ValidationError::TooLong {
                field: "project.description",
                max: 20_000,
            });
        }
        Ok(())
    }

    pub fn set_status(&mut self, next: ProjectStatus, now: DateTime<Utc>) {
        self.status = next;
        self.updated_at = now;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MilestoneStatus {
    Open,
    Done,
    Cancelled,
}

impl MilestoneStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            MilestoneStatus::Open => "open",
            MilestoneStatus::Done => "done",
            MilestoneStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "open" => Some(Self::Open),
            "done" => Some(Self::Done),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Milestone {
    pub id: MilestoneId,
    pub project_id: ProjectId,
    pub title: String,
    pub due_at: Option<DateTime<Utc>>,
    pub status: MilestoneStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Milestone {
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_required("milestone.title", &self.title, 300)
    }
}

/// A handoff note between the two operators, answering the PRD's five
/// questions explicitly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffNote {
    pub id: NoteId,
    pub project_id: ProjectId,
    pub author: Actor,
    pub inspected: String,
    pub found: String,
    pub action_taken: String,
    pub unresolved: String,
    pub next_step: String,
    pub created_at: DateTime<Utc>,
}

impl HandoffNote {
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_required("note.found", &self.found, 20_000)?;
        Ok(())
    }

    pub fn summary(&self) -> String {
        format!(
            "{}: {} -> next: {}",
            self.author.display_name, self.found, self.next_step
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceState {
    Unknown,
    Healthy,
    Missing,
    Dirty,
}

impl WorkspaceState {
    pub fn as_str(&self) -> &'static str {
        match self {
            WorkspaceState::Unknown => "unknown",
            WorkspaceState::Healthy => "healthy",
            WorkspaceState::Missing => "missing",
            WorkspaceState::Dirty => "dirty",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "unknown" => Some(Self::Unknown),
            "healthy" => Some(Self::Healthy),
            "missing" => Some(Self::Missing),
            "dirty" => Some(Self::Dirty),
            _ => None,
        }
    }
}

/// Local workspace metadata for a project. Environment secrets are stored
/// as references, never copied inline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub project_id: ProjectId,
    pub local_path: String,
    pub remote: Option<String>,
    pub active_branch: Option<String>,
    pub git_identity_name: Option<String>,
    pub git_identity_email: Option<String>,
    pub last_opened_at: Option<DateTime<Utc>>,
    pub dev_commands: Vec<String>,
    pub env_refs: Vec<String>,
    pub toolchain_notes: String,
    pub state: WorkspaceState,
    pub agent_config_ref: Option<String>,
    pub updated_at: DateTime<Utc>,
}

impl Workspace {
    pub fn new(project_id: ProjectId, local_path: impl Into<String>, now: DateTime<Utc>) -> Self {
        Self {
            project_id,
            local_path: local_path.into(),
            remote: None,
            active_branch: None,
            git_identity_name: None,
            git_identity_email: None,
            last_opened_at: None,
            dev_commands: Vec::new(),
            env_refs: Vec::new(),
            toolchain_notes: String::new(),
            state: WorkspaceState::Unknown,
            agent_config_ref: None,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_required("workspace.local_path", &self.local_path, 4096)?;
        if let Some(email) = &self.git_identity_email {
            if !email.contains('@') {
                return Err(ValidationError::Invalid {
                    field: "workspace.git_identity_email",
                    value: email.clone(),
                });
            }
        }
        Ok(())
    }
}
