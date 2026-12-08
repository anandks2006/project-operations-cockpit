use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Stored GitHub identity metadata. `credential_ref` points at the OS
/// credential store; it is never a token.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GithubIdentity {
    pub id: String,
    pub operator_id: String,
    pub login: String,
    pub app_kind: String,
    pub credential_ref: String,
    pub permissions: Value,
    pub connected_at: DateTime<Utc>,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub entity_type: String,
    pub entity_id: String,
    pub project_id: Option<String>,
    pub title: String,
    pub snippet: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncConflict {
    pub id: i64,
    pub entity_type: String,
    pub entity_id: String,
    pub local_version: i64,
    pub incoming_version: i64,
    pub incoming_event_id: String,
    pub payload: Value,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredEvent {
    pub seq: i64,
    pub envelope: poc_core::EventEnvelope,
    pub synced: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxStats {
    pub pending: i64,
    pub synced: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticReport {
    pub generated_at: DateTime<Utc>,
    pub app_version: String,
    pub schema_version: u32,
    pub database_location: String,
    pub integrity: String,
    pub counts: std::collections::BTreeMap<String, i64>,
    pub pending_events: i64,
    pub open_conflicts: i64,
    pub last_sync_at: Option<String>,
}

impl DiagnosticReport {
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        out.push_str("# Project Operations Cockpit diagnostics\n\n");
        out.push_str(&format!(
            "- Generated: {}\n",
            self.generated_at.to_rfc3339()
        ));
        out.push_str(&format!("- App version: {}\n", self.app_version));
        out.push_str(&format!("- Schema version: {}\n", self.schema_version));
        out.push_str(&format!("- Database: {}\n", self.database_location));
        out.push_str(&format!("- Integrity: {}\n", self.integrity));
        out.push_str(&format!("- Pending events: {}\n", self.pending_events));
        out.push_str(&format!("- Open conflicts: {}\n", self.open_conflicts));
        out.push_str(&format!(
            "- Last sync: {}\n",
            self.last_sync_at.as_deref().unwrap_or("never")
        ));
        out.push_str("\n## Record counts\n\n");
        for (table, count) in &self.counts {
            out.push_str(&format!("- {table}: {count}\n"));
        }
        out
    }
}
