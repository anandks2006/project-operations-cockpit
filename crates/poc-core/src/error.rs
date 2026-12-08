use thiserror::Error;

/// Errors produced when constructing or validating stable identifiers.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum IdError {
    #[error("identifier must not be empty")]
    Empty,
    #[error("identifier is too long (maximum {max} characters): {length}")]
    TooLong { max: usize, length: usize },
    #[error("identifier contains an unsupported character: {value:?}")]
    InvalidCharacter { value: String },
}

/// Errors produced when constructing actors.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ActorError {
    #[error("actor id must not be empty")]
    EmptyId,
    #[error("actor display name must not be empty")]
    EmptyName,
}

/// Errors produced when validating synchronized events.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum EventError {
    #[error("unsupported event schema version {found}; this build supports {supported}")]
    UnsupportedSchemaVersion { found: u32, supported: u32 },
    #[error("event field `{0}` must not be empty")]
    EmptyField(&'static str),
    #[error("entity version must be positive, got {0}")]
    InvalidEntityVersion(i64),
}

/// Errors produced by requirement state transitions.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum RequirementError {
    #[error("requirement is already in status {0}")]
    NoChange(String),
    #[error("an AI agent may not mark a requirement {0}")]
    AgentForbidden(String),
    #[error("verification evidence is required before a requirement can be verified")]
    VerificationRequired,
    #[error("automation may only verify with a deterministic verification record")]
    DeterministicVerificationRequired,
    #[error("verification evidence belongs to a different requirement or project")]
    EvidenceMismatch,
    #[error("verification must be performed by the actor recording it")]
    VerifierMismatch,
    #[error("unknown requirement status: {0}")]
    UnknownStatus(String),
}

/// Errors produced by action-item status changes.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ActionError {
    #[error("action item is already in status {0}")]
    NoChange(String),
    #[error("invalid action status transition: {from} -> {to}")]
    InvalidTransition { from: String, to: String },
}

/// Errors produced by authorization checks.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PermissionError {
    #[error("{actor} ({actor_type}) is not permitted to perform `{capability}`")]
    Denied {
        actor: String,
        actor_type: String,
        capability: String,
    },
}

/// Errors produced when validating domain records.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ValidationError {
    #[error("{field} must not be empty")]
    Empty { field: &'static str },
    #[error("{field} exceeds the maximum length of {max}")]
    TooLong { field: &'static str, max: usize },
    #[error("invalid value for {field}: {value}")]
    Invalid { field: &'static str, value: String },
}
