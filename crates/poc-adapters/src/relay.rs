//! WebSocket relay client for the provider-independent synchronization
//! protocol.
//!
//! The relay is a dumb, durable, ordered log: peers append versioned events,
//! receive an `appended` acknowledgement with the assigned sequence number,
//! and replay anything after their cursor when they reconnect. A Cloudflare
//! Durable Object implementation lives in `infra/cloudflare-relay/`; tests
//! here validate the client against an in-process relay.

use crate::secrets::Secret;
use futures_util::{SinkExt, StreamExt};
use poc_core::events::EventEnvelope;
use serde::Deserialize;
use serde_json::json;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

#[derive(Debug, Error)]
pub enum RelayError {
    #[error("relay transport error: {0}")]
    Transport(String),
    #[error("relay protocol error: {0}")]
    Protocol(String),
    #[error("relay json error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Frames the relay sends to a client.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayNotice {
    /// Sent immediately after connecting, before replay.
    Ready {
        latest_seq: i64,
        replayed_from: i64,
    },
    /// A persisted event (replayed or live).
    Event {
        seq: i64,
        event: Box<EventEnvelope>,
    },
    /// Acknowledgement to the appending client only.
    Appended {
        event_id: String,
        seq: i64,
    },
    Acknowledged {
        seq: i64,
    },
    Error {
        message: String,
    },
}

type RelaySocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct RelayClient {
    socket: RelaySocket,
    _token: Option<Secret>,
}

impl RelayClient {
    /// Connects and subscribes from `cursor` (exclusive).
    pub async fn connect(
        url: &str,
        peer: &str,
        cursor: i64,
        token: Option<&str>,
    ) -> Result<Self, RelayError> {
        if peer.is_empty()
            || !peer
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(RelayError::Protocol(
                "peer name must be alphanumeric with - or _".to_string(),
            ));
        }
        let separator = if url.contains('?') { '&' } else { '?' };
        let target = format!("{url}{separator}peer={peer}&cursor={cursor}");
        let mut request = target
            .into_client_request()
            .map_err(|error| RelayError::Transport(error.to_string()))?;
        if let Some(token) = token {
            let value = HeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|error| RelayError::Protocol(error.to_string()))?;
            request.headers_mut().insert("authorization", value);
        }
        let (socket, _) = connect_async(request)
            .await
            .map_err(|error| RelayError::Transport(error.to_string()))?;
        Ok(Self {
            socket,
            _token: token.map(Secret::new),
        })
    }

    pub async fn append(&mut self, event: &EventEnvelope) -> Result<(), RelayError> {
        let message = Message::Text(serde_json::to_string(
            &json!({ "type": "append", "event": event }),
        )?);
        self.socket
            .send(message)
            .await
            .map_err(|error| RelayError::Transport(error.to_string()))
    }

    pub async fn ack(&mut self, seq: i64) -> Result<(), RelayError> {
        let message = Message::Text(serde_json::to_string(
            &json!({ "type": "ack", "seq": seq }),
        )?);
        self.socket
            .send(message)
            .await
            .map_err(|error| RelayError::Transport(error.to_string()))
    }

    /// Reads the next protocol notice, skipping transport keep-alives.
    pub async fn next(&mut self) -> Result<RelayNotice, RelayError> {
        loop {
            match self.socket.next().await {
                Some(Ok(Message::Text(text))) => {
                    return Ok(serde_json::from_str(&text)?);
                }
                Some(Ok(Message::Binary(bytes))) => {
                    return Ok(serde_json::from_slice(&bytes)?);
                }
                Some(Ok(Message::Close(_))) | None => {
                    return Err(RelayError::Transport(
                        "relay closed the connection".to_string(),
                    ))
                }
                Some(Err(error)) => return Err(RelayError::Transport(error.to_string())),
                Some(Ok(_)) => continue,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poc_core::actors::Actor;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use tokio::net::TcpListener;
    use tokio::sync::{mpsc, Mutex};

    #[derive(Default)]
    struct Hub {
        events: Vec<EventEnvelope>,
        next_seq: i64,
        peers: HashMap<u64, mpsc::UnboundedSender<Message>>,
    }

    fn event(author: Actor, requirement: &str) -> EventEnvelope {
        EventEnvelope::new(
            &author,
            "requirement",
            requirement,
            "status_changed",
            json!({ "snapshot": { "id": requirement } }),
            1,
            chrono::Utc::now(),
        )
    }

    async fn spawn_relay() -> (String, Arc<Mutex<Hub>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let hub = Arc::new(Mutex::new(Hub {
            next_seq: 1,
            ..Default::default()
        }));
        let relay_hub = hub.clone();
        let counter = Arc::new(AtomicU64::new(0));
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let hub = relay_hub.clone();
                let peer_id = counter.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                        return;
                    };
                    let (tx, mut rx) = mpsc::unbounded_channel();
                    {
                        let mut state = hub.lock().await;
                        let latest = state.next_seq - 1;
                        let _ = tx.send(Message::Text(
                            json!({ "type": "ready", "latest_seq": latest, "replayed_from": 0 })
                                .to_string(),
                        ));
                        let replay: Vec<(i64, EventEnvelope)> = state
                            .events
                            .iter()
                            .enumerate()
                            .map(|(index, event)| (index as i64 + 1, event.clone()))
                            .collect();
                        for (seq, event) in replay {
                            let _ = tx.send(Message::Text(
                                json!({ "type": "event", "seq": seq, "event": event }).to_string(),
                            ));
                        }
                        state.peers.insert(peer_id, tx.clone());
                    }

                    loop {
                        tokio::select! {
                            incoming = socket.next() => {
                                match incoming {
                                    Some(Ok(Message::Text(text))) => {
                                        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
                                        if value["type"] == "append" {
                                            let event: EventEnvelope = serde_json::from_value(value["event"].clone()).unwrap();
                                            let mut state = hub.lock().await;
                                            let seq = state.next_seq;
                                            state.next_seq += 1;
                                            state.events.push(event.clone());
                                            if let Some(sender) = state.peers.get(&peer_id) {
                                                let _ = sender.send(Message::Text(json!({
                                                    "type": "appended",
                                                    "event_id": event.event_id,
                                                    "seq": seq
                                                }).to_string()));
                                            }
                                            let frame = json!({ "type": "event", "seq": seq, "event": event }).to_string();
                                            for (id, sender) in &state.peers {
                                                if *id != peer_id {
                                                    let _ = sender.send(Message::Text(frame.clone()));
                                                }
                                            }
                                        } else if value["type"] == "ack" {
                                            if let Some(seq) = value["seq"].as_i64() {
                                                if let Some(sender) = hub.lock().await.peers.get(&peer_id) {
                                                    let _ = sender.send(Message::Text(json!({ "type": "acknowledged", "seq": seq }).to_string()));
                                                }
                                            }
                                        }
                                    }
                                    _ => break,
                                }
                            }
                            outgoing = rx.recv() => {
                                match outgoing {
                                    Some(message) => {
                                        if socket.send(message).await.is_err() { break; }
                                    }
                                    None => break,
                                }
                            }
                        }
                    }
                    hub.lock().await.peers.remove(&peer_id);
                });
            }
        });
        (format!("ws://{address}/relay"), hub)
    }

    #[tokio::test]
    async fn relay_clients_append_replay_and_stream() {
        let (url, hub) = spawn_relay().await;
        let mut a = RelayClient::connect(&url, "operator-a", 0, Some("secret"))
            .await
            .unwrap();
        assert!(matches!(a.next().await.unwrap(), RelayNotice::Ready { .. }));

        let first = event(Actor::operator_a(), "AUTH-001");
        a.append(&first).await.unwrap();
        match a.next().await.unwrap() {
            RelayNotice::Appended { event_id, seq } => {
                assert_eq!(event_id, first.event_id);
                assert_eq!(seq, 1);
            }
            other => panic!("expected appended, got {other:?}"),
        }

        // A later peer replays the persisted event.
        let mut b = RelayClient::connect(&url, "operator-b", 0, None)
            .await
            .unwrap();
        assert!(matches!(b.next().await.unwrap(), RelayNotice::Ready { .. }));
        match b.next().await.unwrap() {
            RelayNotice::Event { seq, event } => {
                assert_eq!(seq, 1);
                assert_eq!(event.event_id, first.event_id);
            }
            other => panic!("expected replay, got {other:?}"),
        }

        // Live delivery: only the appender gets `appended`, the other peer gets the event.
        let second = event(Actor::operator_b(), "AUTH-002");
        a.append(&second).await.unwrap();
        assert!(matches!(
            a.next().await.unwrap(),
            RelayNotice::Appended { seq: 2, .. }
        ));
        match b.next().await.unwrap() {
            RelayNotice::Event { seq, event } => {
                assert_eq!(seq, 2);
                assert_eq!(event.event_id, second.event_id);
            }
            other => panic!("expected live event, got {other:?}"),
        }

        assert_eq!(hub.lock().await.events.len(), 2);

        a.ack(2).await.unwrap();
        assert_eq!(
            a.next().await.unwrap(),
            RelayNotice::Acknowledged { seq: 2 }
        );
    }

    #[tokio::test]
    async fn unreachable_relay_is_a_transport_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let result =
            RelayClient::connect(&format!("ws://{address}/relay"), "operator-a", 0, None).await;
        assert!(matches!(result, Err(RelayError::Transport(_))));
    }
}
