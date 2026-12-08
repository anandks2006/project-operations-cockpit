use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("identifier error: {0}")]
    Id(#[from] poc_core::IdError),
    #[error("domain validation error: {0}")]
    Domain(#[from] poc_core::ValidationError),
    #[error("event validation error: {0}")]
    Event(#[from] poc_core::EventError),
    #[error("requirement error: {0}")]
    Requirement(#[from] poc_core::RequirementError),
    #[error("action error: {0}")]
    Action(#[from] poc_core::ActionError),
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },
    #[error("storage lock poisoned by an earlier panic")]
    LockPoisoned,
    #[error("corrupt stored value: {0}")]
    Corrupt(String),
    #[error("migration {version} failed: {message}")]
    Migration { version: u32, message: String },
    #[error("unsupported synchronized entity type: {0}")]
    UnsupportedEntity(String),
    #[error("invalid state: {0}")]
    InvalidState(String),
    #[error("backup verification failed: {0}")]
    BackupVerification(String),
}

pub type Result<T> = std::result::Result<T, StorageError>;

pub fn corrupt(context: &str, value: impl std::fmt::Display) -> StorageError {
    StorageError::Corrupt(format!("{context}: {value}"))
}
