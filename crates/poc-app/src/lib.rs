//! Project Operations Cockpit application layer: local HTTP API, embedded
//! operator UI, demo seeding, and the `poc` command-line entry point.

pub mod agent_api;
pub mod api;
pub mod auth;
pub mod automation;
pub mod broker_api;
pub mod broker_client;
pub mod browser_api;
pub mod bulk_api;
pub mod bulk_runner;
pub mod device;
pub mod error;
pub mod git_credential;
pub mod git_ops;
pub mod github_api;
pub mod github_connection;
pub mod github_worker;
pub mod intake_csv;
pub mod launch;
pub mod mcp;
pub mod mcp_config;
pub mod notifications_api;
pub mod open_workspace;
pub mod provider_health;
pub mod readiness;
pub mod reports;
pub mod seed;
pub mod server;
pub mod settings_api;
pub mod settings_service;
pub mod state;
pub mod sync_api;
pub mod sync_client;
pub mod terminal;
pub mod terminal_api;
pub mod ui;

pub use error::{ApiError, ApiResult};
pub use state::AppState;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
