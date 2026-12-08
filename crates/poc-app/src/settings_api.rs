//! Integration settings API. Plain configuration is stored in SQLite;
//! secrets go to the OS credential store and are never returned.

use crate::error::{ApiError, ApiResult};
use crate::settings_service;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Deserialize)]
pub struct PlainSettingsRequest {
    pub github_client_id: Option<String>,
    pub editor_command: Option<String>,
    pub relay_url: Option<String>,
    pub peer_sync_url: Option<String>,
    pub serve_host: Option<String>,
    pub serve_port: Option<String>,
    pub broker_url: Option<String>,
}

pub async fn get_settings(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    let settings = settings_service::load(&state.storage, state.credential_store.as_ref())
        .map_err(ApiError::internal)?;
    Ok(Json(json!(settings)))
}

pub async fn update_settings(
    State(state): State<Arc<AppState>>,
    Json(body): Json<PlainSettingsRequest>,
) -> ApiResult<Json<Value>> {
    for (key, value) in [
        (settings_service::GITHUB_CLIENT_ID, body.github_client_id),
        (settings_service::EDITOR_COMMAND, body.editor_command),
        (settings_service::RELAY_URL, body.relay_url),
        (settings_service::PEER_SYNC_URL, body.peer_sync_url),
        (settings_service::SERVE_HOST, body.serve_host),
        (settings_service::SERVE_PORT, body.serve_port),
        (settings_service::BROKER_URL, body.broker_url),
    ] {
        if let Some(value) = value {
            settings_service::set_plain(&state.storage, key, &value)?;
        }
    }
    let settings = settings_service::load(&state.storage, state.credential_store.as_ref())
        .map_err(ApiError::internal)?;
    Ok(Json(json!(settings)))
}

#[derive(Deserialize)]
pub struct SecretRequest {
    pub key: String,
    pub value: String,
}

/// Stores a write-only secret (GitHub OAuth client secret, relay token, peer
/// sync token) in the OS credential store.
pub async fn set_secret(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SecretRequest>,
) -> ApiResult<Json<Value>> {
    if !settings_service::SECRET_KEYS.contains(&body.key.as_str()) {
        return Err(ApiError::bad_request(format!(
            "unsupported secret key `{}`",
            body.key
        )));
    }
    settings_service::set_secret(state.credential_store.as_ref(), &body.key, &body.value)
        .map_err(ApiError::internal)?;
    Ok(Json(json!({ "stored": body.key })))
}

pub async fn delete_secret(
    State(state): State<Arc<AppState>>,
    Path(key): Path<String>,
) -> ApiResult<Json<Value>> {
    if !settings_service::SECRET_KEYS.contains(&key.as_str()) {
        return Err(ApiError::bad_request(format!(
            "unsupported secret key `{key}`"
        )));
    }
    settings_service::delete_secret(state.credential_store.as_ref(), &key)
        .map_err(ApiError::internal)?;
    Ok(Json(json!({ "deleted": key })))
}
