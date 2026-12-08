use crate::github_connection::GithubDeviceFlow;
use crate::open_workspace::ExternalOpener;
use poc_adapters::github::GithubClient;
use poc_adapters::secrets::CredentialStore;
use poc_core::actors::Actor;
use poc_storage::Storage;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// A device-flow authorization the operator has started but not completed.
#[derive(Clone, Debug)]
pub struct PendingDeviceCode {
    pub code: poc_adapters::DeviceCode,
    pub interval: u64,
    pub started_at: chrono::DateTime<chrono::Utc>,
}

/// Construction inputs for [`AppState`]. Explicit so tests can substitute
/// every external boundary (GitHub, credential store, opener, terminals).
pub struct AppStateConfig {
    pub storage: Arc<Storage>,
    pub data_dir: PathBuf,
    pub app_version: String,
    /// Connected GitHub identities by identity id. Each has its own client and
    /// token; they are never mixed.
    pub github_clients: HashMap<String, Arc<dyn GithubClient>>,
    pub active_github_identity: Option<String>,
    pub device_flow: Option<Arc<dyn GithubDeviceFlow>>,
    pub credential_store: Arc<dyn CredentialStore>,
    pub terminals: Arc<crate::terminal::TerminalManager>,
    pub opener: Arc<dyn ExternalOpener>,
}

pub struct AppState {
    pub storage: Arc<Storage>,
    pub data_dir: PathBuf,
    pub app_version: String,
    github_clients: Mutex<HashMap<String, Arc<dyn GithubClient>>>,
    active_github_identity: Mutex<Option<String>>,
    pub device_flow: Option<Arc<dyn GithubDeviceFlow>>,
    pub device_codes: Mutex<HashMap<String, PendingDeviceCode>>,
    pub credential_store: Arc<dyn CredentialStore>,
    pub terminals: Arc<crate::terminal::TerminalManager>,
    pub opener: Arc<dyn ExternalOpener>,
}

impl AppState {
    pub fn new(config: AppStateConfig) -> Self {
        Self {
            storage: config.storage,
            data_dir: config.data_dir,
            app_version: config.app_version,
            github_clients: Mutex::new(config.github_clients),
            active_github_identity: Mutex::new(config.active_github_identity),
            device_flow: config.device_flow,
            device_codes: Mutex::new(HashMap::new()),
            credential_store: config.credential_store,
            terminals: config.terminals,
            opener: config.opener,
        }
    }

    /// Client for a specific identity, if its session is stored.
    pub fn github_for_identity(&self, identity_id: &str) -> Option<Arc<dyn GithubClient>> {
        self.github_clients
            .lock()
            .expect("github lock")
            .get(identity_id)
            .cloned()
    }

    pub fn active_github_identity(&self) -> Option<String> {
        // Read the persisted setting first so a switch made by another process
        // (the MCP gateway) is visible here without a restart.
        if let Ok(Some(value)) = self
            .storage
            .get_setting(crate::settings_service::ACTIVE_GITHUB_IDENTITY)
        {
            return Some(value);
        }
        self.active_github_identity
            .lock()
            .expect("github identity lock")
            .clone()
    }

    pub fn active_github(&self) -> Option<Arc<dyn GithubClient>> {
        let identity = self.active_github_identity()?;
        self.github_for_identity(&identity)
    }

    pub fn set_active_github_identity(&self, identity: Option<String>) {
        *self
            .active_github_identity
            .lock()
            .expect("github identity lock") = identity;
    }

    pub fn register_github_client(&self, identity_id: &str, client: Arc<dyn GithubClient>) {
        self.github_clients
            .lock()
            .expect("github lock")
            .insert(identity_id.to_string(), client);
        let mut active = self
            .active_github_identity
            .lock()
            .expect("github identity lock");
        if active.is_none() {
            *active = Some(identity_id.to_string());
        }
    }

    pub fn replace_github_clients(&self, clients: HashMap<String, Arc<dyn GithubClient>>) {
        let ids: Vec<String> = clients.keys().cloned().collect();
        *self.github_clients.lock().expect("github lock") = clients;
        let mut active = self
            .active_github_identity
            .lock()
            .expect("github identity lock");
        let keep = active
            .as_deref()
            .map(|id| ids.iter().any(|candidate| candidate == id))
            .unwrap_or(false);
        if !keep {
            *active = ids.first().cloned();
        }
    }

    pub fn connected_github_identity_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .github_clients
            .lock()
            .expect("github lock")
            .keys()
            .cloned()
            .collect();
        ids.sort();
        ids
    }
}

/// The authenticated operator for the current request, inserted by the
/// session middleware and consumed by handlers as an axum `Extension`.
#[derive(Clone, Debug)]
pub struct CurrentOperator(pub Actor);
