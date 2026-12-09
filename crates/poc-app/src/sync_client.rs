//! Outbound synchronization clients shared by the CLI and the API.
//!
//! Configuration comes from Settings (URLs) and the OS credential store
//! (tokens); nothing here reads command-line flags.

use chrono::Utc;
use poc_adapters::{RelayClient, RelayError, RelayNotice};
use poc_core::events::{ApplyOutcome, EventEnvelope};
use poc_storage::Storage;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

#[derive(Clone, Copy)]
pub(crate) enum SyncTransport {
    Peer,
    Relay,
}

impl SyncTransport {
    fn observation_key(self) -> &'static str {
        match self {
            Self::Peer => "peer_exchange_observation",
            Self::Relay => "relay_exchange_observation",
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ExchangeObservation {
    endpoint_fingerprint: String,
    pub(crate) observed_at: String,
    pub(crate) succeeded: bool,
}

fn endpoint_fingerprint(url: &str) -> String {
    format!("{:x}", Sha256::digest(url.as_bytes()))
}

pub(crate) fn record_observation(
    storage: &Storage,
    transport: SyncTransport,
    url: &str,
    succeeded: bool,
) {
    let observation = ExchangeObservation {
        endpoint_fingerprint: endpoint_fingerprint(url),
        observed_at: Utc::now().to_rfc3339(),
        succeeded,
    };
    if let Ok(json) = serde_json::to_string(&observation) {
        // A diagnostic write must not change the result of a completed exchange.
        let _ = storage.sync_state_set(transport.observation_key(), &json);
    }
}

pub(crate) fn exchange_observation(
    storage: &Storage,
    transport: SyncTransport,
    url: &str,
) -> Result<Option<ExchangeObservation>, poc_storage::StorageError> {
    Ok(storage
        .sync_state_get(transport.observation_key())?
        .and_then(|value| serde_json::from_str::<ExchangeObservation>(&value).ok())
        .filter(|value| value.endpoint_fingerprint == endpoint_fingerprint(url)))
}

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
    let result = http_exchange(storage, url, peer, token).await;
    record_observation(storage, SyncTransport::Peer, url, result.is_ok());
    result
}

async fn http_exchange(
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

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| SyncClientError::Http(error.to_string()))?;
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
    let result = relay_exchange(storage, url, peer, token).await;
    record_observation(storage, SyncTransport::Relay, url, result.is_ok());
    result
}

async fn relay_exchange(
    storage: &Storage,
    url: &str,
    peer: &str,
    token: Option<&str>,
) -> Result<RelayExchangeReport, SyncClientError> {
    let cursor: i64 = storage
        .sync_state_get("relay_cursor")?
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let mut client = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        RelayClient::connect(url, peer, cursor, token),
    )
    .await
    .map_err(|_| SyncClientError::Http("relay connection timed out".into()))??;
    let pending = storage.pending_events(1000)?;
    for stored in &pending {
        client.append(&stored.envelope).await?;
    }

    let mut applied = 0;
    let mut idle = false;
    let mut ready = false;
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
            Ok(Ok(RelayNotice::Ready { .. })) => ready = true,
            Ok(Ok(RelayNotice::Acknowledged { .. })) => {}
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
    if !ready {
        return Err(SyncClientError::Http(
            "relay did not confirm the exchange".into(),
        ));
    }
    storage.sync_state_set("last_sync_at", &Utc::now().to_rfc3339())?;
    Ok(RelayExchangeReport {
        sent: pending.len(),
        applied,
        idle,
    })
}
