//! Outbound synchronization clients shared by the CLI and the API.
//!
//! Configuration comes from Settings (URLs) and the OS credential store
//! (tokens); nothing here reads command-line flags.

use chrono::Utc;
use poc_adapters::{RelayClient, RelayError, RelayNotice};
use poc_core::events::{ApplyOutcome, EventEnvelope};
use poc_storage::Storage;
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SyncClientError {
    #[error("configuration: {0}")]
    Configuration(String),
    #[error("http transport: {0}")]
    Http(String),
    #[error("relay: {0}")]
    Relay(#[from] RelayError),
    #[error("storage: {0}")]
    Storage(#[from] poc_storage::StorageError),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct HttpExchangeReport {
    pub sent: usize,
    pub received: usize,
    pub applied: usize,
    pub acknowledged: usize,
}

/// Exchanges events with a peer's `/api/sync/peer` endpoint. Events are
/// acknowledged one exchange later (at-least-once delivery).
pub async fn run_http_exchange(
    storage: &Storage,
    url: &str,
    peer: &str,
    token: &str,
) -> Result<HttpExchangeReport, SyncClientError> {
    let ack: Vec<String> = storage
        .sync_state_get("http_ack_pending")?
        .and_then(|value| serde_json::from_str(&value).ok())
        .unwrap_or_default();
    let pending = storage.pending_events(1000)?;
    let events: Vec<EventEnvelope> = pending
        .iter()
        .map(|stored| stored.envelope.clone())
        .collect();

    let client = reqwest::Client::new();
    let response = client
        .post(format!("{}/api/sync/peer", url.trim_end_matches('/')))
        .bearer_auth(token)
        .json(&serde_json::json!({
            "peer_name": peer,
            "events": events,
            "ack_event_ids": ack,
        }))
        .send()
        .await
        .map_err(|error| SyncClientError::Http(error.to_string()))?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(SyncClientError::Http(format!("{status} {text}")));
    }
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|error| SyncClientError::Http(error.to_string()))?;
    let incoming: Vec<EventEnvelope> = serde_json::from_value(body["events"].clone())?;

    let mut applied = 0;
    let mut next_ack = Vec::new();
    for event in &incoming {
        if storage.apply_incoming_event(event)? == ApplyOutcome::Applied {
            applied += 1;
        }
        next_ack.push(event.event_id.clone());
    }
    storage.sync_state_set("http_ack_pending", &serde_json::to_string(&next_ack)?)?;
    storage.sync_state_set("last_sync_at", &Utc::now().to_rfc3339())?;
    Ok(HttpExchangeReport {
        sent: events.len(),
        received: incoming.len(),
        applied,
        acknowledged: ack.len(),
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RelayExchangeReport {
    pub sent: usize,
    pub applied: usize,
    pub idle: bool,
}

/// Exchanges events through the WebSocket relay, updating the durable cursor
/// only for events that are applied or already known.
pub async fn run_relay_exchange(
    storage: &Storage,
    url: &str,
    peer: &str,
    token: Option<&str>,
) -> Result<RelayExchangeReport, SyncClientError> {
    let cursor: i64 = storage
        .sync_state_get("relay_cursor")?
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let mut client = RelayClient::connect(url, peer, cursor, token).await?;
    let pending = storage.pending_events(1000)?;
    for stored in &pending {
        client.append(&stored.envelope).await?;
    }

    let mut applied = 0;
    let mut idle = false;
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(5), client.next()).await {
            Ok(Ok(RelayNotice::Event { seq, event })) => {
                if storage.event_seen(&event.event_id)? {
                    storage.sync_state_set("relay_cursor", &seq.to_string())?;
                    continue;
                }
                match storage.apply_incoming_event(&event)? {
                    ApplyOutcome::Applied | ApplyOutcome::Duplicate => {
                        storage.sync_state_set("relay_cursor", &seq.to_string())?;
                        applied += 1;
                    }
                    _ => break,
                }
            }
            Ok(Ok(RelayNotice::Appended { event_id, seq })) => {
                storage.mark_events_synced(std::slice::from_ref(&event_id))?;
                storage.sync_state_set("relay_cursor", &seq.to_string())?;
            }
            Ok(Ok(RelayNotice::Ready { .. })) | Ok(Ok(RelayNotice::Acknowledged { .. })) => {}
            Ok(Ok(RelayNotice::Error { message })) => {
                return Err(SyncClientError::Http(format!("relay error: {message}")))
            }
            Ok(Err(error)) => return Err(SyncClientError::Relay(error)),
            Err(_) => {
                idle = true;
                break;
            }
        }
    }
    storage.sync_state_set("last_sync_at", &Utc::now().to_rfc3339())?;
    Ok(RelayExchangeReport {
        sent: pending.len(),
        applied,
        idle,
    })
}
