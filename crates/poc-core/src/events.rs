use crate::actors::{Actor, ActorType};
use crate::error::EventError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Version of the synchronized event envelope. Increment only with a
/// documented migration story for older events.
pub const EVENT_SCHEMA_VERSION: u32 = 1;

/// A versioned, provider-independent event exchanged between operator
/// instances.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub event_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub actor_id: String,
    pub actor_type: ActorType,
    pub entity_type: String,
    pub entity_id: String,
    pub operation: String,
    pub payload: Value,
    pub entity_version: i64,
    pub created_at: DateTime<Utc>,
    pub schema_version: u32,
    /// Originating installation. Optional so pre-v13 events stay readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
}

impl EventEnvelope {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        actor: &Actor,
        entity_type: impl Into<String>,
        entity_id: impl Into<String>,
        operation: impl Into<String>,
        payload: Value,
        entity_version: i64,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            event_id: uuid::Uuid::new_v4().to_string(),
            project_id: None,
            actor_id: actor.id.clone(),
            actor_type: actor.actor_type,
            entity_type: entity_type.into(),
            entity_id: entity_id.into(),
            operation: operation.into(),
            payload,
            entity_version,
            created_at: now,
            schema_version: EVENT_SCHEMA_VERSION,
            device_id: None,
        }
    }

    pub fn with_device(mut self, device_id: impl Into<String>) -> Self {
        self.device_id = Some(device_id.into());
        self
    }

    pub fn for_project(mut self, project_id: impl Into<String>) -> Self {
        self.project_id = Some(project_id.into());
        self
    }

    pub fn validate(&self) -> Result<(), EventError> {
        if self.schema_version != EVENT_SCHEMA_VERSION {
            return Err(EventError::UnsupportedSchemaVersion {
                found: self.schema_version,
                supported: EVENT_SCHEMA_VERSION,
            });
        }
        for (name, value) in [
            ("event_id", self.event_id.as_str()),
            ("actor_id", self.actor_id.as_str()),
            ("entity_type", self.entity_type.as_str()),
            ("entity_id", self.entity_id.as_str()),
            ("operation", self.operation.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(EventError::EmptyField(name));
            }
        }
        if self.entity_version <= 0 {
            return Err(EventError::InvalidEntityVersion(self.entity_version));
        }
        Ok(())
    }
}

/// Result of applying an incoming event to the local replica.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// Applied to the local replica.
    Applied,
    /// Already seen (idempotent duplicate); nothing changed.
    Duplicate,
    /// Entity version gap: stored until earlier events arrive.
    QueuedOutOfOrder { expected: i64, received: i64 },
    /// Same entity version with different content: needs operator resolution.
    Conflict {
        local_version: i64,
        incoming_version: i64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event() -> EventEnvelope {
        EventEnvelope::new(
            &Actor::operator_a(),
            "requirement",
            "AUTH-001",
            "status_changed",
            serde_json::json!({"new_value": "merged"}),
            1,
            Utc::now(),
        )
        .for_project("proj-1")
    }

    #[test]
    fn envelope_round_trips_with_schema_version() {
        let event = event();
        event.validate().unwrap();
        let json = serde_json::to_string(&event).unwrap();
        let back: EventEnvelope = serde_json::from_str(&json).unwrap();
        assert_eq!(back, event);
        assert_eq!(back.schema_version, EVENT_SCHEMA_VERSION);
        assert_eq!(back.project_id.as_deref(), Some("proj-1"));
    }

    #[test]
    fn rejects_unknown_schema_and_bad_versions() {
        let mut unknown_schema = event();
        unknown_schema.schema_version = 999;
        assert!(matches!(
            unknown_schema.validate(),
            Err(EventError::UnsupportedSchemaVersion { .. })
        ));

        let mut bad_version = event();
        bad_version.entity_version = 0;
        assert_eq!(
            bad_version.validate(),
            Err(EventError::InvalidEntityVersion(0))
        );

        let mut empty_id = event();
        empty_id.entity_id = String::new();
        assert_eq!(
            empty_id.validate(),
            Err(EventError::EmptyField("entity_id"))
        );
    }
}
