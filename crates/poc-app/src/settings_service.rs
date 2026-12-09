//! Integration configuration split between non-secret SQLite settings and
//! write-only secrets in the OS credential store.
//!
//! The UI can paste credentials here, but the API never returns them: secret
//! responses are booleans ("set"/"not set") only.

use poc_adapters::secrets::{CredentialStore, Secret};
use poc_storage::Storage;
use serde::Serialize;

pub const GITHUB_CLIENT_ID: &str = "github_client_id";
pub const GITHUB_CLIENT_SECRET: &str = "github_client_secret";
pub const EDITOR_COMMAND: &str = "editor_command";
pub const RELAY_URL: &str = "relay_url";
pub const RELAY_TOKEN: &str = "relay_token";
pub const PEER_SYNC_URL: &str = "peer_sync_url";
pub const PEER_SYNC_TOKEN: &str = "peer_sync_token";
pub const PEER_ACCEPT_TOKEN: &str = "peer_accept_token";
pub const SERVE_HOST: &str = "serve_host";
pub const SERVE_PORT: &str = "serve_port";
pub const ACTIVE_GITHUB_IDENTITY: &str = "active_github_identity";
pub const BROKER_URL: &str = "broker_url";

/// Credential-store service for per-operator broker tokens.
pub const BROKER_CREDENTIAL_SERVICE: &str = "broker";

pub const SETTINGS_SECRET_SERVICE: &str = "poc-settings";
pub const SECRET_KEYS: [&str; 4] = [
    GITHUB_CLIENT_SECRET,
    RELAY_TOKEN,
    PEER_SYNC_TOKEN,
    PEER_ACCEPT_TOKEN,
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct IntegrationSettings {
    pub github_client_id: Option<String>,
    pub editor_command: Option<String>,
    pub relay_url: Option<String>,
    pub peer_sync_url: Option<String>,
    pub serve_host: Option<String>,
    pub serve_port: Option<String>,
    pub broker_url: Option<String>,
    pub github_client_secret_set: Option<bool>,
    pub relay_token_set: Option<bool>,
    pub peer_sync_token_set: Option<bool>,
    pub peer_accept_token_set: Option<bool>,
}

pub fn get_plain(
    storage: &Storage,
    key: &str,
) -> Result<Option<String>, poc_storage::StorageError> {
    storage.get_setting(key)
}

pub fn set_plain(
    storage: &Storage,
    key: &str,
    value: &str,
) -> Result<(), poc_storage::StorageError> {
    if value.trim().is_empty() {
        storage.delete_setting(key)
    } else {
        storage.set_setting(key, value.trim())
    }
}

pub fn get_secret(store: &dyn CredentialStore, key: &str) -> Result<Option<Secret>, String> {
    store
        .get(SETTINGS_SECRET_SERVICE, key)
        .map_err(|error| error.to_string())
}

pub fn set_secret(store: &dyn CredentialStore, key: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err("secret must not be empty".to_string());
    }
    store
        .set(SETTINGS_SECRET_SERVICE, key, &Secret::new(value))
        .map_err(|error| error.to_string())
}

pub fn delete_secret(store: &dyn CredentialStore, key: &str) -> Result<(), String> {
    store
        .delete(SETTINGS_SECRET_SERVICE, key)
        .map_err(|error| error.to_string())
}

pub fn load(storage: &Storage, store: &dyn CredentialStore) -> Result<IntegrationSettings, String> {
    let plain = |key: &str| storage.get_setting(key).map_err(|error| error.to_string());
    let present = |key| get_secret(store, key).ok().map(|secret| secret.is_some());
    Ok(IntegrationSettings {
        github_client_id: plain(GITHUB_CLIENT_ID)?,
        editor_command: plain(EDITOR_COMMAND)?,
        relay_url: plain(RELAY_URL)?,
        peer_sync_url: plain(PEER_SYNC_URL)?,
        serve_host: plain(SERVE_HOST)?,
        serve_port: plain(SERVE_PORT)?,
        broker_url: plain(BROKER_URL)?,
        github_client_secret_set: present(GITHUB_CLIENT_SECRET),
        relay_token_set: present(RELAY_TOKEN),
        peer_sync_token_set: present(PEER_SYNC_TOKEN),
        peer_accept_token_set: present(PEER_ACCEPT_TOKEN),
    })
}

/// Generates (and stores) the token this replica accepts from peers. Returned
/// once so the operator can configure the other machine.
pub fn generate_peer_accept_token(store: &dyn CredentialStore) -> Result<String, String> {
    let mut bytes = [0u8; 32];
    use rand::RngCore;
    rand::thread_rng().fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    set_secret(store, PEER_ACCEPT_TOKEN, &token)?;
    Ok(token)
}

/// Resolves the GitHub OAuth client id from stored settings, then env.
pub fn github_client_id(storage: &Storage) -> Result<Option<String>, String> {
    Ok(get_plain(storage, GITHUB_CLIENT_ID)
        .map_err(|error| error.to_string())?
        .or_else(|| std::env::var("POC_GITHUB_CLIENT_ID").ok()))
}

/// Resolves the OAuth client secret from the credential store, then env.
pub fn github_client_secret(store: &dyn CredentialStore) -> Result<Option<Secret>, String> {
    Ok(get_secret(store, GITHUB_CLIENT_SECRET)?.or_else(|| {
        std::env::var("POC_GITHUB_CLIENT_SECRET")
            .ok()
            .map(Secret::new)
    }))
}
