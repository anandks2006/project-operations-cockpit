use crate::error::ActorError;
use serde::{Deserialize, Serialize};

pub const OPERATOR_A_ID: &str = "operator-a";
pub const OPERATOR_B_ID: &str = "operator-b";

/// Distinguishes human operators from automation and AI agents so that
/// attribution and permission rules can never silently blur.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorType {
    Operator,
    Automation,
    Agent,
}

impl ActorType {
    pub fn as_str(&self) -> &'static str {
        match self {
            ActorType::Operator => "operator",
            ActorType::Automation => "automation",
            ActorType::Agent => "agent",
        }
    }
}

impl std::fmt::Display for ActorType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The identity responsible for an action. Every meaningful operation in the
/// cockpit carries one of these.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Actor {
    pub id: String,
    pub actor_type: ActorType,
    pub display_name: String,
}

impl Actor {
    pub fn new(
        id: impl Into<String>,
        actor_type: ActorType,
        display_name: impl Into<String>,
    ) -> Result<Self, ActorError> {
        let id = id.into();
        let display_name = display_name.into();
        if id.trim().is_empty() {
            return Err(ActorError::EmptyId);
        }
        if display_name.trim().is_empty() {
            return Err(ActorError::EmptyName);
        }
        Ok(Self {
            id,
            actor_type,
            display_name,
        })
    }

    pub fn operator_a() -> Self {
        Self {
            id: OPERATOR_A_ID.to_string(),
            actor_type: ActorType::Operator,
            display_name: "Operator A".to_string(),
        }
    }

    pub fn operator_b() -> Self {
        Self {
            id: OPERATOR_B_ID.to_string(),
            actor_type: ActorType::Operator,
            display_name: "Operator B".to_string(),
        }
    }

    pub fn automation(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            id: format!("automation:{name}"),
            actor_type: ActorType::Automation,
            display_name: format!("Automation ({name})"),
        }
    }

    pub fn agent(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            id: format!("agent:{name}"),
            actor_type: ActorType::Agent,
            display_name: format!("Agent ({name})"),
        }
    }

    pub fn is_operator(&self) -> bool {
        self.actor_type == ActorType::Operator
    }

    pub fn is_agent(&self) -> bool {
        self.actor_type == ActorType::Agent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actor_types_are_distinct_and_serializable() {
        let a = Actor::operator_a();
        let b = Actor::operator_b();
        let automation = Actor::automation("scheduler");
        let agent = Actor::agent("coding-agent");

        assert_ne!(a.id, b.id);
        assert_ne!(a.actor_type, automation.actor_type);
        assert_ne!(automation.actor_type, agent.actor_type);
        assert!(a.is_operator());
        assert!(!agent.is_operator());
        assert!(agent.is_agent());

        let json = serde_json::to_string(&agent).unwrap();
        assert!(json.contains("\"actor_type\":\"agent\""));
    }

    #[test]
    fn rejects_empty_identity_fields() {
        assert_eq!(
            Actor::new("", ActorType::Operator, "Nobody"),
            Err(ActorError::EmptyId)
        );
        assert_eq!(
            Actor::new("x", ActorType::Agent, " "),
            Err(ActorError::EmptyName)
        );
    }
}
