use crate::actors::Actor;
use crate::error::RequirementError;
use crate::ids::{ProjectId, RequirementId, VerificationId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Priority {
    #[serde(rename = "P0")]
    P0,
    #[serde(rename = "P1")]
    P1,
    #[serde(rename = "P2")]
    P2,
}

impl Priority {
    pub fn as_str(&self) -> &'static str {
        match self {
            Priority::P0 => "P0",
            Priority::P1 => "P1",
            Priority::P2 => "P2",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "P0" => Some(Self::P0),
            "P1" => Some(Self::P1),
            "P2" => Some(Self::P2),
            _ => None,
        }
    }
}

impl std::fmt::Display for Priority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Requirement lifecycle. `Merged` is deliberately distinct from `Verified`:
/// a merged PR is evidence, not proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementStatus {
    NotStarted,
    InDevelopment,
    LinkedToPr,
    Merged,
    ReadyForVerification,
    Verified,
    Reopened,
    Deferred,
    Rejected,
}

impl RequirementStatus {
    pub const ALL: [RequirementStatus; 9] = [
        RequirementStatus::NotStarted,
        RequirementStatus::InDevelopment,
        RequirementStatus::LinkedToPr,
        RequirementStatus::Merged,
        RequirementStatus::ReadyForVerification,
        RequirementStatus::Verified,
        RequirementStatus::Reopened,
        RequirementStatus::Deferred,
        RequirementStatus::Rejected,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            RequirementStatus::NotStarted => "not_started",
            RequirementStatus::InDevelopment => "in_development",
            RequirementStatus::LinkedToPr => "linked_to_pr",
            RequirementStatus::Merged => "merged",
            RequirementStatus::ReadyForVerification => "ready_for_verification",
            RequirementStatus::Verified => "verified",
            RequirementStatus::Reopened => "reopened",
            RequirementStatus::Deferred => "deferred",
            RequirementStatus::Rejected => "rejected",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == value)
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            RequirementStatus::Verified | RequirementStatus::Rejected
        )
    }
}

impl std::fmt::Display for RequirementStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How verification was established. An AI completion claim is not a method.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationMethod {
    ManualReview,
    TestExecution,
    DeterministicCheck,
    ExternalEvidence,
}

impl VerificationMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            VerificationMethod::ManualReview => "manual_review",
            VerificationMethod::TestExecution => "test_execution",
            VerificationMethod::DeterministicCheck => "deterministic_check",
            VerificationMethod::ExternalEvidence => "external_evidence",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "manual_review" => Some(Self::ManualReview),
            "test_execution" => Some(Self::TestExecution),
            "deterministic_check" => Some(Self::DeterministicCheck),
            "external_evidence" => Some(Self::ExternalEvidence),
            _ => None,
        }
    }
}

/// Recorded evidence for marking a requirement verified. Stored immutably.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationRecord {
    pub id: VerificationId,
    pub project_id: ProjectId,
    pub requirement_id: RequirementId,
    pub performed_by: Actor,
    pub method: VerificationMethod,
    pub evidence: String,
    pub created_at: DateTime<Utc>,
}

impl VerificationRecord {
    pub fn validate(&self) -> Result<(), RequirementError> {
        if self.evidence.trim().is_empty() {
            return Err(RequirementError::VerificationRequired);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirement {
    pub project_id: ProjectId,
    pub id: RequirementId,
    pub title: String,
    pub description: String,
    pub priority: Priority,
    pub status: RequirementStatus,
    pub prd_version: u32,
    pub notes: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Requirement {
    pub fn new(
        project_id: ProjectId,
        id: RequirementId,
        title: impl Into<String>,
        priority: Priority,
        prd_version: u32,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            project_id,
            id,
            title: title.into(),
            description: String::new(),
            priority,
            status: RequirementStatus::NotStarted,
            prd_version,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    /// Globally unique synchronization key (`project/requirement`), because
    /// requirement ids like `AUTH-001` are only unique within a project.
    pub fn entity_key(&self) -> String {
        format!("{}/{}", self.project_id, self.id)
    }

    /// Applies a status change with the PRD's verification guard rails:
    /// - an AI agent can never verify (or merge) a requirement;
    /// - `Verified` always needs a matching verification record;
    /// - automation may only verify through a deterministic check.
    pub fn apply_status(
        &mut self,
        next: RequirementStatus,
        actor: &Actor,
        verification: Option<&VerificationRecord>,
        now: DateTime<Utc>,
    ) -> Result<(RequirementStatus, RequirementStatus), RequirementError> {
        let previous = self.status;
        if previous == next {
            return Err(RequirementError::NoChange(next.to_string()));
        }

        if actor.is_agent()
            && matches!(
                next,
                RequirementStatus::Verified | RequirementStatus::Merged
            )
        {
            return Err(RequirementError::AgentForbidden(next.to_string()));
        }

        if next == RequirementStatus::Verified {
            let verification = verification.ok_or(RequirementError::VerificationRequired)?;
            verification.validate()?;
            if verification.project_id != self.project_id || verification.requirement_id != self.id
            {
                return Err(RequirementError::EvidenceMismatch);
            }
            if verification.performed_by.id != actor.id {
                return Err(RequirementError::VerifierMismatch);
            }
            if !actor.is_operator() {
                if actor.actor_type == crate::actors::ActorType::Agent {
                    return Err(RequirementError::AgentForbidden(next.to_string()));
                }
                if verification.method != VerificationMethod::DeterministicCheck {
                    return Err(RequirementError::DeterministicVerificationRequired);
                }
            }
        }

        self.status = next;
        self.updated_at = now;
        Ok((previous, next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::Actor;

    fn setup() -> (Requirement, ProjectId, VerificationId) {
        let now = Utc::now();
        let project_id = ProjectId::new("proj-1").unwrap();
        let req = Requirement::new(
            project_id.clone(),
            RequirementId::new("AUTH-001").unwrap(),
            "Authentication",
            Priority::P0,
            1,
            now,
        );
        (req, project_id, VerificationId::new("ver-1").unwrap())
    }

    fn verification(
        project_id: &ProjectId,
        performer: &Actor,
        method: VerificationMethod,
    ) -> VerificationRecord {
        VerificationRecord {
            id: VerificationId::new("ver-1").unwrap(),
            project_id: project_id.clone(),
            requirement_id: RequirementId::new("AUTH-001").unwrap(),
            performed_by: performer.clone(),
            method,
            evidence: "cargo test auth::login passed".to_string(),
            created_at: Utc::now(),
        }
    }

    #[test]
    fn merge_does_not_imply_verified() {
        let (mut req, _project_id, _) = setup();
        let operator = Actor::operator_a();
        req.apply_status(RequirementStatus::Merged, &operator, None, Utc::now())
            .unwrap();
        assert_eq!(req.status, RequirementStatus::Merged);

        let err = req
            .apply_status(RequirementStatus::Verified, &operator, None, Utc::now())
            .unwrap_err();
        assert_eq!(err, RequirementError::VerificationRequired);
        assert_eq!(req.status, RequirementStatus::Merged);
    }

    #[test]
    fn operator_can_verify_with_matching_evidence() {
        let (mut req, project_id, _) = setup();
        let operator = Actor::operator_a();
        let evidence = verification(&project_id, &operator, VerificationMethod::TestExecution);
        req.apply_status(
            RequirementStatus::Verified,
            &operator,
            Some(&evidence),
            Utc::now(),
        )
        .unwrap();
        assert_eq!(req.status, RequirementStatus::Verified);
    }

    #[test]
    fn agent_cannot_verify_or_merge() {
        let (mut req, project_id, _) = setup();
        let agent = Actor::agent("coding-agent");
        let evidence = verification(&project_id, &agent, VerificationMethod::ManualReview);
        assert!(matches!(
            req.apply_status(
                RequirementStatus::Verified,
                &agent,
                Some(&evidence),
                Utc::now()
            ),
            Err(RequirementError::AgentForbidden(_))
        ));
        assert!(matches!(
            req.apply_status(RequirementStatus::Merged, &agent, None, Utc::now()),
            Err(RequirementError::AgentForbidden(_))
        ));
    }

    #[test]
    fn automation_needs_deterministic_check_to_verify() {
        let (mut req, project_id, _) = setup();
        let automation = Actor::automation("verifier");
        let manual = verification(&project_id, &automation, VerificationMethod::ManualReview);
        assert_eq!(
            req.apply_status(
                RequirementStatus::Verified,
                &automation,
                Some(&manual),
                Utc::now()
            )
            .unwrap_err(),
            RequirementError::DeterministicVerificationRequired
        );
        let deterministic = verification(
            &project_id,
            &automation,
            VerificationMethod::DeterministicCheck,
        );
        req.apply_status(
            RequirementStatus::Verified,
            &automation,
            Some(&deterministic),
            Utc::now(),
        )
        .unwrap();
        assert_eq!(req.status, RequirementStatus::Verified);
    }

    #[test]
    fn entity_key_is_project_scoped() {
        let (requirement, _, _) = setup();
        assert_eq!(requirement.entity_key(), "proj-1/AUTH-001");
    }

    #[test]
    fn evidence_for_another_requirement_is_rejected() {
        let (mut req, project_id, _) = setup();
        let operator = Actor::operator_a();
        let mut evidence = verification(&project_id, &operator, VerificationMethod::ManualReview);
        evidence.requirement_id = RequirementId::new("AUTH-002").unwrap();
        assert_eq!(
            req.apply_status(
                RequirementStatus::Verified,
                &operator,
                Some(&evidence),
                Utc::now()
            )
            .unwrap_err(),
            RequirementError::EvidenceMismatch
        );
        assert_eq!(req.status, RequirementStatus::NotStarted);
    }
}
