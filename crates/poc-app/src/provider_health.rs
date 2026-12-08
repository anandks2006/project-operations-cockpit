//! Separate health reporting per provider.
//!
//! These statuses are deliberately local and conservative. `ok` means the
//! local configuration/connection was checked here; `unvalidated` means the
//! provider is configured but no live check has been performed by Rivet. A
//! failure in one provider is never reported as a failure of another.

use crate::broker_api::broker_status_value;
use crate::error::{ApiError, ApiResult};
use crate::settings_service;
use crate::state::{AppState, CurrentOperator};
use axum::extract::State;
use axum::{Extension, Json};
use serde_json::{json, Value};
use std::sync::Arc;

fn entry(status: &str, detail: impl Into<String>, live_validated: bool) -> Value {
    json!({
        "status": status,
        "detail": detail.into(),
        "live_validated": live_validated,
    })
}

fn tailscale_status(peer_url: Option<&str>, serve_host: Option<&str>) -> Value {
    let looks_private = |value: &str| {
        value.contains("100.") || value.contains(".ts.net") || value.starts_with("127.0.0.1")
    };
    match peer_url {
        None => entry(
            "not_configured",
            "No peer sync URL configured; set a Tailscale address in Settings",
            false,
        ),
        Some(url) if !looks_private(url) => entry(
            "unvalidated",
            format!("Peer URL configured ({url}); reachability not checked"),
            false,
        ),
        Some(url) => entry(
            "unvalidated",
            format!(
                "Private peer URL configured ({url}), local serve host {}; no tailnet connection test has run",
                serve_host.unwrap_or("default")
            ),
            false,
        ),
    }
}

pub async fn provider_health(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
) -> ApiResult<Json<Value>> {
    let integrity = state.storage.integrity_check()?;
    let schema = state.storage.schema_version()?;
    let local_db = if integrity == "ok" {
        entry("ok", format!("Integrity ok, schema v{schema}"), true)
    } else {
        entry("degraded", format!("Integrity check: {integrity}"), true)
    };

    let client_id =
        settings_service::get_plain(&state.storage, settings_service::GITHUB_CLIENT_ID)?;
    let identities = state.storage.list_github_identities()?;
    let connected = state.connected_github_identity_ids();
    let github = if client_id.is_none() && identities.is_empty() {
        entry(
            "not_configured",
            "No GitHub client id or identities configured",
            false,
        )
    } else if connected.is_empty() {
        entry(
            "degraded",
            format!(
                "{} identity record(s), none connected locally",
                identities.len()
            ),
            false,
        )
    } else {
        entry(
            "ok",
            format!(
                "{} connected identity record(s) on this install",
                connected.len()
            ),
            false,
        )
    };

    let broker_status = broker_status_value(state.as_ref(), &actor.id).await?;
    let broker = if broker_status["reachable"] == true {
        entry("ok", "Broker health endpoint answered", false)
    } else if broker_status["configured"] == true {
        entry(
            "degraded",
            broker_status["error"]
                .as_str()
                .unwrap_or("Broker configured but not reachable"),
            false,
        )
    } else {
        entry("not_configured", "No broker URL configured", false)
    };

    let peer_url = settings_service::get_plain(&state.storage, settings_service::PEER_SYNC_URL)?;
    let serve_host = settings_service::get_plain(&state.storage, settings_service::SERVE_HOST)?;
    let tailscale = tailscale_status(peer_url.as_deref(), serve_host.as_deref());

    let relay_url = settings_service::get_plain(&state.storage, settings_service::RELAY_URL)?;
    let relay_token_set = state
        .credential_store
        .get(
            settings_service::SETTINGS_SECRET_SERVICE,
            settings_service::RELAY_TOKEN,
        )
        .map_err(|error| ApiError::internal(error.to_string()))?
        .is_some();
    let cloudflare = match relay_url {
        None => entry(
            "not_configured",
            "No Cloudflare relay URL configured",
            false,
        ),
        Some(url) => entry(
            "unvalidated",
            format!(
                "Relay URL configured ({url}); relay token {}. Deployment not validated",
                if relay_token_set { "set" } else { "not set" }
            ),
            false,
        ),
    };

    Ok(Json(json!({
        "providers": {
            "local_db": local_db,
            "github": github,
            "broker": broker,
            "tailscale": tailscale,
            "cloudflare": cloudflare,
        },
        "note": "Independent provider statuses. ok = checked locally; unvalidated = configured but no live provider check performed. Failures are never reassigned to another provider."
    })))
}
