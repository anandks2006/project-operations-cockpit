use crate::actors::{Actor, ActorType};
use crate::error::PermissionError;
use serde::{Deserialize, Serialize};

/// Capabilities the cockpit checks before performing work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    ViewProjects,
    EditRegistry,
    ManageRepositories,
    RunGitOperations,
    DestructiveGitOperations,
    ReviewPullRequests,
    VerifyRequirements,
    ManageCredentials,
    RunAgentTools,
    ApproveAgentTools,
    ManageWorkspaces,
    ManageSettings,
    RunBackgroundJobs,
    CreateBackups,
}

impl Capability {
    pub fn as_str(&self) -> &'static str {
        match self {
            Capability::ViewProjects => "view_projects",
            Capability::EditRegistry => "edit_registry",
            Capability::ManageRepositories => "manage_repositories",
            Capability::RunGitOperations => "run_git_operations",
            Capability::DestructiveGitOperations => "destructive_git_operations",
            Capability::ReviewPullRequests => "review_pull_requests",
            Capability::VerifyRequirements => "verify_requirements",
            Capability::ManageCredentials => "manage_credentials",
            Capability::RunAgentTools => "run_agent_tools",
            Capability::ApproveAgentTools => "approve_agent_tools",
            Capability::ManageWorkspaces => "manage_workspaces",
            Capability::ManageSettings => "manage_settings",
            Capability::RunBackgroundJobs => "run_background_jobs",
            Capability::CreateBackups => "create_backups",
        }
    }
}

impl std::fmt::Display for Capability {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// High-impact capabilities that require explicit confirmation before the
/// action is executed.
pub fn requires_confirmation(capability: Capability) -> bool {
    matches!(
        capability,
        Capability::DestructiveGitOperations
            | Capability::ManageCredentials
            | Capability::ApproveAgentTools
            | Capability::ManageSettings
    )
}

fn deny(actor: &Actor, capability: Capability) -> PermissionError {
    PermissionError::Denied {
        actor: actor.id.clone(),
        actor_type: actor.actor_type.as_str().to_string(),
        capability: capability.as_str().to_string(),
    }
}

/// Authorizes a capability for an actor.
///
/// - Operators may use every capability (high-impact ones additionally need
///   confirmation at the call site).
/// - Automation may only run background work, read projects, and create
///   backups; it may never verify requirements or manage credentials.
/// - Agents start from an explicit per-session allowlist and are denied
///   high-impact capabilities regardless of the allowlist.
pub fn authorize(
    actor: &Actor,
    capability: Capability,
    agent_allowlist: &[Capability],
) -> Result<(), PermissionError> {
    match actor.actor_type {
        ActorType::Operator => Ok(()),
        ActorType::Automation => match capability {
            Capability::ViewProjects
            | Capability::RunBackgroundJobs
            | Capability::CreateBackups => Ok(()),
            _ => Err(deny(actor, capability)),
        },
        ActorType::Agent => {
            let forbidden = matches!(
                capability,
                Capability::ManageCredentials
                    | Capability::DestructiveGitOperations
                    | Capability::VerifyRequirements
                    | Capability::ApproveAgentTools
                    | Capability::ManageSettings
            );
            if forbidden || !agent_allowlist.contains(&capability) {
                return Err(deny(actor, capability));
            }
            Ok(())
        }
    }
}

/// Role held on a specific project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRole {
    Owner,
    Reviewer,
    Viewer,
}

impl ProjectRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProjectRole::Owner => "owner",
            ProjectRole::Reviewer => "reviewer",
            ProjectRole::Viewer => "viewer",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "owner" => Some(Self::Owner),
            "reviewer" => Some(Self::Reviewer),
            "viewer" => Some(Self::Viewer),
            _ => None,
        }
    }

    pub fn allows(&self, capability: ProjectCapability) -> bool {
        match self {
            ProjectRole::Owner => true,
            ProjectRole::Reviewer => matches!(
                capability,
                ProjectCapability::View | ProjectCapability::Review | ProjectCapability::Verify
            ),
            ProjectRole::Viewer => capability == ProjectCapability::View,
        }
    }
}

impl std::fmt::Display for ProjectRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Capability within a project. `View` is shared registry access for every
/// authenticated operator; the rest require a role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectCapability {
    View,
    Review,
    Verify,
    Edit,
    Admin,
}

impl ProjectCapability {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProjectCapability::View => "view",
            ProjectCapability::Review => "review",
            ProjectCapability::Verify => "verify",
            ProjectCapability::Edit => "edit",
            ProjectCapability::Admin => "admin",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operators_can_do_operational_work() {
        let op = Actor::operator_a();
        for cap in [
            Capability::EditRegistry,
            Capability::RunGitOperations,
            Capability::VerifyRequirements,
        ] {
            authorize(&op, cap, &[]).unwrap();
        }
    }

    #[test]
    fn automation_cannot_verify_or_manage_credentials() {
        let automation = Actor::automation("scheduler");
        authorize(&automation, Capability::RunBackgroundJobs, &[]).unwrap();
        assert!(authorize(&automation, Capability::VerifyRequirements, &[]).is_err());
        assert!(authorize(&automation, Capability::ManageCredentials, &[]).is_err());
    }

    #[test]
    fn agents_are_limited_to_their_allowlist_and_never_get_high_impact_caps() {
        let agent = Actor::agent("coder");
        let allowlist = [
            Capability::ViewProjects,
            Capability::RunAgentTools,
            Capability::VerifyRequirements,
        ];
        authorize(&agent, Capability::ViewProjects, &allowlist).unwrap();
        authorize(&agent, Capability::RunAgentTools, &allowlist).unwrap();
        // Even if listed, verification and destructive git stay denied.
        assert!(authorize(&agent, Capability::VerifyRequirements, &allowlist).is_err());
        assert!(authorize(&agent, Capability::DestructiveGitOperations, &allowlist).is_err());
        // Not in the allowlist.
        assert!(authorize(&agent, Capability::EditRegistry, &allowlist).is_err());
    }

    #[test]
    fn destructive_capabilities_require_confirmation() {
        assert!(requires_confirmation(Capability::DestructiveGitOperations));
        assert!(requires_confirmation(Capability::ManageCredentials));
        assert!(!requires_confirmation(Capability::ViewProjects));
    }
}
