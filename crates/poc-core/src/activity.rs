use crate::actors::Actor;
use crate::ids::{ActivityId, ProjectId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A meaningful local activity/audit record. Payloads must be free of
/// secrets; see `redact`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActivityEvent {
    pub id: ActivityId,
    pub project_id: Option<ProjectId>,
    pub actor: Actor,
    pub entity_type: String,
    pub entity_id: String,
    pub operation: String,
    pub summary: String,
    pub payload: Value,
    pub created_at: DateTime<Utc>,
}

impl ActivityEvent {
    pub fn new(
        actor: Actor,
        entity_type: impl Into<String>,
        entity_id: impl Into<String>,
        operation: impl Into<String>,
        summary: impl Into<String>,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            id: ActivityId::generate(),
            project_id: None,
            actor,
            entity_type: entity_type.into(),
            entity_id: entity_id.into(),
            operation: operation.into(),
            summary: summary.into(),
            payload: Value::Null,
            created_at: now,
        }
    }

    pub fn for_project(mut self, project_id: ProjectId) -> Self {
        self.project_id = Some(project_id);
        self
    }

    pub fn with_payload(mut self, payload: Value) -> Self {
        self.payload = payload;
        self
    }
}
