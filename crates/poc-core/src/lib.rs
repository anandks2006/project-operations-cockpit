//! Core domain for Project Operations Cockpit.
//!
//! This crate is UI-independent and provider-independent. It owns the
//! vocabulary (students, projects, requirements, actions, activities), the
//! versioned event envelope used for synchronization, permission rules, and
//! secret redaction.

pub mod actions;
pub mod activity;
pub mod actors;
pub mod domain;
pub mod error;
pub mod events;
pub mod ids;
pub mod permissions;
pub mod prd;
pub mod redaction;
pub mod requirements;

pub use actors::{Actor, ActorType};
pub use error::{
    ActionError, ActorError, EventError, IdError, PermissionError, RequirementError,
    ValidationError,
};
pub use events::{ApplyOutcome, EventEnvelope, EVENT_SCHEMA_VERSION};
pub use permissions::{
    authorize, requires_confirmation, Capability, ProjectCapability, ProjectRole,
};
pub use prd::{
    diff_requirements, extract_requirement_ids, parse_requirements, ParsedRequirement,
    PrdChangeKind, PrdDiff, PrdDiffEntry,
};
