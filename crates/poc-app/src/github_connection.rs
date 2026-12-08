use crate::state::AppState;
use poc_adapters::github::GithubClient;
use poc_adapters::github_http::UreqTransport;
use poc_adapters::secrets::{CredentialStore, KeyringCredentialStore, Secret};
use poc_adapters::{DeviceCode, DeviceFlowClient, GithubError, HttpGithubClient, PollOutcome};
use poc_core::ids::ProjectId;
use poc_storage::Storage;
use std::collections::HashMap;
use std::sync::Arc;

pub const CREDENTIAL_SERVICE: &str = "github";
pub const CREDENTIAL_NAMESPACE: &str = "ProjectOperationsCockpit";

pub fn keyring_store() -> KeyringCredentialStore {
    KeyringCredentialStore::new(CREDENTIAL_NAMESPACE)
}

/// Builds one client per identity whose token is present in the credential
/// store. Identities never share a client or a token.
pub fn load_connections(
    storage: &Storage,
    store: &dyn CredentialStore,
) -> Result<HashMap<String, Arc<dyn GithubClient>>, String> {
    let mut clients: HashMap<String, Arc<dyn GithubClient>> = HashMap::new();
    for identity in storage
        .list_github_identities()
        .map_err(|e| e.to_string())?
    {
        let Some(secret) = store
            .get(CREDENTIAL_SERVICE, &identity.credential_ref)
            .map_err(|e| e.to_string())?
        else {
            continue;
        };
        let client = HttpGithubClient::new(secret).map_err(|e| e.to_string())?;
        clients.insert(identity.id, Arc::new(client));
    }
    Ok(clients)
}

/// Resolves the client for a project: the identity pinned on its repository
/// wins; otherwise the active identity is used. A pinned-but-disconnected
/// identity is an error, never a silent fallback to a different account.
pub fn client_for_project(
    state: &AppState,
    project_id: &ProjectId,
) -> Result<Option<Arc<dyn GithubClient>>, String> {
    let repositories = state
        .storage
        .list_repositories(project_id)
        .map_err(|e| e.to_string())?;
    if let Some(identity_id) = repositories
        .first()
        .and_then(|repository| repository.identity_ref.clone())
    {
        return Ok(state.github_for_identity(&identity_id));
    }
    Ok(state.active_github())
}

pub fn store_token(
    store: &dyn CredentialStore,
    credential_ref: &str,
    token: &str,
) -> Result<(), String> {
    if credential_ref.trim().is_empty() {
        return Err("credential reference must not be empty".to_string());
    }
    store
        .set(CREDENTIAL_SERVICE, credential_ref, &Secret::new(token))
        .map_err(|e| e.to_string())
}

pub fn credential_present(
    store: &dyn CredentialStore,
    credential_ref: &str,
) -> Result<bool, String> {
    Ok(store
        .get(CREDENTIAL_SERVICE, credential_ref)
        .map_err(|e| e.to_string())?
        .is_some())
}

pub fn delete_token(store: &dyn CredentialStore, credential_ref: &str) -> Result<(), String> {
    store
        .delete(CREDENTIAL_SERVICE, credential_ref)
        .map_err(|e| e.to_string())
}

/// Device-flow seam so the authorization endpoints can be tested without
/// network access.
pub trait GithubDeviceFlow: Send + Sync {
    fn request_code(&self) -> Result<DeviceCode, GithubError>;
    fn poll(&self, device_code: &str) -> Result<PollOutcome, GithubError>;
}

pub struct LiveDeviceFlow {
    client: DeviceFlowClient<UreqTransport>,
}

impl LiveDeviceFlow {
    pub fn new(
        client_id: impl Into<String>,
        client_secret: Option<Secret>,
    ) -> Result<Self, String> {
        let client = DeviceFlowClient::new(client_id, client_secret).map_err(|e| e.to_string())?;
        Ok(Self { client })
    }

    /// Configured by `POC_GITHUB_CLIENT_ID` (and optionally
    /// `POC_GITHUB_CLIENT_SECRET` when the OAuth app requires one).
    pub fn from_env() -> Result<Option<Self>, String> {
        let Ok(client_id) = std::env::var("POC_GITHUB_CLIENT_ID") else {
            return Ok(None);
        };
        let client_secret = std::env::var("POC_GITHUB_CLIENT_SECRET")
            .ok()
            .map(Secret::new);
        Self::new(client_id, client_secret).map(Some)
    }
}

impl GithubDeviceFlow for LiveDeviceFlow {
    fn request_code(&self) -> Result<DeviceCode, GithubError> {
        self.client.request_device_code("repo read:user")
    }

    fn poll(&self, device_code: &str) -> Result<PollOutcome, GithubError> {
        self.client.poll_once(device_code)
    }
}
