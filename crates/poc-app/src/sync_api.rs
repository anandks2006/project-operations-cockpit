//! Peer-to-peer HTTP synchronization.
//!
//! This is the transport seam that Tailscale (or any private network) can
//! carry: the peer endpoint is protected by a per-replica shared token, not an
//! operator session, and events are only marked delivered when the peer
//! acknowledges them on a later exchange (at-least-once delivery).

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use chrono::Utc;
use poc_core::events::{ApplyOutcome, EventEnvelope};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Deserialize)]
pub struct PeerExchangeRequest {
    pub peer_name: String,
    #[serde(default)]
    pub events: Vec<EventEnvelope>,
    /// Event ids the peer confirms it has durably applied.
    #[serde(default)]
    pub ack_event_ids: Vec<String>,
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(|value| value.trim().to_string())
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        difference |= a ^ b;
    }
    difference == 0
}

fn outcome_label(outcome: &ApplyOutcome) -> &'static str {
    match outcome {
        ApplyOutcome::Applied => "applied",
        ApplyOutcome::Duplicate => "duplicate",
        ApplyOutcome::QueuedOutOfOrder { .. } => "queued_out_of_order",
        ApplyOutcome::Conflict { .. } => "conflict",
    }
}

pub async fn peer_exchange(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<PeerExchangeRequest>,
) -> ApiResult<Json<Value>> {
    let presented = bearer_token(&headers)
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Peer token required"))?;
    let expected = crate::settings_service::get_secret(
        state.credential_store.as_ref(),
        crate::settings_service::PEER_ACCEPT_TOKEN,
    )
    .map_err(ApiError::internal)?
    .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Peer token not configured"))?;
    if !constant_time_eq(&presented, expected.expose()) {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "Invalid peer token",
        ));
    }

    // Acknowledge events the peer durably applied.
    if !body.ack_event_ids.is_empty() {
        state.storage.mark_events_synced(&body.ack_event_ids)?;
    }

    let mut outcomes = Vec::new();
    for event in &body.events {
        let outcome = state.storage.apply_incoming_event(event)?;
        outcomes.push(json!({
            "event_id": event.event_id,
            "outcome": outcome_label(&outcome),
        }));
    }

    // Hand over pending events; they stay in the outbox until the peer acks.
    let pending = state.storage.pending_events(1000)?;
    let events: Vec<&EventEnvelope> = pending.iter().map(|stored| &stored.envelope).collect();
    state
        .storage
        .sync_state_set("last_sync_at", &Utc::now().to_rfc3339())?;

    Ok(Json(json!({
        "peer_name": body.peer_name,
        "outcomes": outcomes,
        "events": events,
        "pending_events": pending.len(),
    })))
}

/// Generates the token this replica accepts from peers and returns it once so
/// the operator can configure the other machine. Stored in the OS credential
/// store, never in SQLite.
pub async fn generate_peer_token(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    let token =
        crate::settings_service::generate_peer_accept_token(state.credential_store.as_ref())
            .map_err(ApiError::internal)?;
    Ok(Json(json!({
        "token": token,
        "note": "Shown once. Configure it on the other machine as its peer sync token."
    })))
}

/// Runs the outbound peer exchange using the URL/token stored in Settings.
pub async fn run_http_sync(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    let url =
        crate::settings_service::get_plain(&state.storage, crate::settings_service::PEER_SYNC_URL)?
            .ok_or_else(|| ApiError::bad_request("Set the Peer sync URL in Settings first"))?;
    let token = crate::settings_service::get_secret(
        state.credential_store.as_ref(),
        crate::settings_service::PEER_SYNC_TOKEN,
    )
    .map_err(ApiError::internal)?
    .ok_or_else(|| ApiError::bad_request("Store the peer sync token in Settings first"))?;
    let peer = state
        .storage
        .sync_state_get("peer_name")?
        .unwrap_or_else(|| "operator".to_string());
    let report = crate::sync_client::run_http_exchange(&state.storage, &url, &peer, token.expose())
        .await
        .map_err(|error| ApiError::bad_request(error.to_string()))?;
    Ok(Json(json!(report)))
}

/// Runs the outbound relay exchange using the URL/token stored in Settings.
pub async fn run_relay_sync(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    let url =
        crate::settings_service::get_plain(&state.storage, crate::settings_service::RELAY_URL)?
            .ok_or_else(|| ApiError::bad_request("Set the Relay URL in Settings first"))?;
    let token = crate::settings_service::get_secret(
        state.credential_store.as_ref(),
        crate::settings_service::RELAY_TOKEN,
    )
    .map_err(ApiError::internal)?;
    let peer = state
        .storage
        .sync_state_get("peer_name")?
        .unwrap_or_else(|| "operator".to_string());
    let report = crate::sync_client::run_relay_exchange(
        &state.storage,
        &url,
        &peer,
        token.as_ref().map(|secret| secret.expose()),
    )
    .await
    .map_err(|error| ApiError::bad_request(error.to_string()))?;
    Ok(Json(json!(report)))
}

/// Uses the managed relay first and falls back to the private peer transport.
/// Local outbox events remain queued if both configured transports fail.
pub async fn run_configured_sync(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    use crate::settings_service::{
        get_plain, get_secret, PEER_SYNC_TOKEN, PEER_SYNC_URL, RELAY_TOKEN, RELAY_URL,
    };
    use crate::sync_client::{record_observation, SyncTransport};

    let relay_url = get_plain(&state.storage, RELAY_URL)?;
    let peer = state
        .storage
        .sync_state_get("peer_name")?
        .unwrap_or_else(|| "operator".to_string());

    if let Some(url) = relay_url.as_deref() {
        if let Ok(token) = get_secret(state.credential_store.as_ref(), RELAY_TOKEN) {
            if let Ok(report) = crate::sync_client::run_relay_exchange(
                &state.storage,
                url,
                &peer,
                token.as_ref().map(|secret| secret.expose()),
            )
            .await
            {
                return Ok(Json(json!({
                    "transport": "cloudflare",
                    "fallback_used": false,
                    "report": report,
                })));
            }
        } else {
            record_observation(&state.storage, SyncTransport::Relay, url, false);
        }
    }

    let relay_failed = relay_url.is_some();
    if let Some(url) = get_plain(&state.storage, PEER_SYNC_URL)? {
        let token = get_secret(state.credential_store.as_ref(), PEER_SYNC_TOKEN).map_err(|_| {
            record_observation(&state.storage, SyncTransport::Peer, &url, false);
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "Tailscale peer credential could not be read; local events remain queued",
            )
        })?;
        if let Some(token) = token {
            let report =
                crate::sync_client::run_http_exchange(&state.storage, &url, &peer, token.expose())
                    .await
                    .map_err(|_| {
                        ApiError::new(
                            StatusCode::SERVICE_UNAVAILABLE,
                            "Tailscale peer is unavailable; local events remain queued",
                        )
                    })?;
            return Ok(Json(json!({
                "transport": "tailscale_peer",
                "fallback_used": relay_failed,
                "report": report,
            })));
        }
    }

    if relay_failed {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Cloudflare relay is unavailable and no authenticated Tailscale peer is configured; local events remain queued",
        ));
    }
    Err(ApiError::bad_request(
        "Configure a Cloudflare relay or an authenticated Tailscale peer in Settings",
    ))
}

#[cfg(test)]
mod tests {
    use super::constant_time_eq;

    #[test]
    fn constant_time_comparison_rejects_mismatches() {
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "ab"));
        assert!(!constant_time_eq("", "a"));
    }
}
