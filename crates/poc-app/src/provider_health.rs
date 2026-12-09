//! Separate health reporting per provider.
//!
//! These statuses are deliberately local and conservative. `ok` means the
//! local configuration/connection was checked here; `unvalidated` means the
//! provider is configured but no live check has been performed by Rivet. A
//! failure in one provider is never reported as a failure of another.

use crate::broker_api::broker_status_value;
use crate::error::ApiResult;
use crate::settings_service;
use crate::state::{AppState, CurrentOperator};
use crate::sync_client::{exchange_observation, SyncTransport};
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

fn exchange_health(
    state: &AppState,
    transport: SyncTransport,
    url: Option<&str>,
    label: &str,
) -> ApiResult<Value> {
    let Some(url) = url else {
        return Ok(entry(
            "not_configured",
            format!("{label} URL is not configured"),
            false,
        ));
    };
    let Some(observation) = exchange_observation(&state.storage, transport, url)? else {
        return Ok(entry(
            "unvalidated",
            format!("No {label} exchange recorded for this endpoint"),
            false,
        ));
    };
    let (status, detail) = if observation.succeeded {
        ("ok", "Last exchange completed")
    } else {
        ("degraded", "Last exchange failed")
    };
    let mut value = entry(status, detail, false);
    value["last_attempt_at"] = json!(observation.observed_at);
    Ok(value)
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
    let tailscale = exchange_health(&state, SyncTransport::Peer, peer_url.as_deref(), "peer")?;
    let relay_url = settings_service::get_plain(&state.storage, settings_service::RELAY_URL)?;
    let cloudflare = exchange_health(&state, SyncTransport::Relay, relay_url.as_deref(), "relay")?;

    Ok(Json(json!({
        "providers": {
            "local_db": local_db,
            "github": github,
            "broker": broker,
            "tailscale": tailscale,
            "cloudflare": cloudflare,
        },
        "note": "Sync statuses reflect the last exchange for the current endpoint. Pilot validation is tracked separately."
    })))
}
