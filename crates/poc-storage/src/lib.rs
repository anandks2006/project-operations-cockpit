//! Local SQLite storage for Project Operations Cockpit.
//!
//! Responsibilities: versioned migrations, repositories for the operational
//! records, an append-only event outbox/inbox with idempotent application and
//! explicit conflict detection, FTS5 search, and backup/export/diagnostics.

pub mod access;
pub mod activity;
pub mod agents;
pub mod browser_profiles;
pub mod bulk;
pub mod checks;
pub mod db;
pub mod devices;
pub mod diagnostics;
pub mod error;
pub mod github_cache;
pub mod jobs;
pub mod journal;
pub mod migrations;
pub mod models;
pub mod notifications;
pub mod operators;
pub mod queue;
pub mod registry;
pub mod registry_import;
pub mod requirements;
pub mod saved_filters;
pub mod search;
pub mod settings;
pub mod student_github;
mod support;
pub mod workspaces;

pub use access::ProjectAccessEntry;
pub use agents::{
    AgentApproval, AgentSession, AgentSessionStatus, AgentToolCall, ApprovalStatus, ToolCallStatus,
};
pub use browser_profiles::BrowserProfile;
pub use bulk::{BulkItem, BulkItemStatus, BulkProgress, BulkRun, BulkRunStatus};
pub use checks::{CheckDefinition, CheckResult, CheckRun};
pub use db::{BackupReport, MigrationReport, Storage};
pub use devices::OperatorDevice;
pub use error::{Result, StorageError};
pub use jobs::{GithubJob, GithubJobStatus};
pub use journal::SyncReport;
pub use models::{
    DiagnosticReport, GithubIdentity, OutboxStats, SearchHit, StoredEvent, SyncConflict,
};
pub use notifications::Notification;
pub use operators::{OperatorAccount, Session};
pub use registry_import::{
    ImportCounts, ImportMode, RegistryBundle, RegistryImportReport, REGISTRY_FORMAT,
};
pub use saved_filters::SavedFilter;
pub use student_github::{StudentGithubHistoryEntry, StudentGithubIdentity};
