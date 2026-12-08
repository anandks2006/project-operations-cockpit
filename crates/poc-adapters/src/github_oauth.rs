//! GitHub OAuth device-flow authorization for a local-first desktop app.
//!
//! Device flow avoids needing a hosted callback server (the PRD targets no
//! dedicated VPS). The client id is configuration, never hardcoded; the client
//! secret, when the OAuth app requires one, is read from the environment and
//! never stored in project records.

use crate::error::GithubError;
use crate::github::{classify_response, github_error, GithubFailureKind, GithubResponseMeta};
use crate::github_http::{HttpRequest, HttpTransport, UreqTransport};
use crate::secrets::Secret;
use serde_json::Value;

const USER_AGENT: &str = "project-operations-cockpit";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PollOutcome {
    Authorized { token: Secret, scope: String },
    Pending,
    SlowDown,
    Denied,
    Expired,
}

pub struct DeviceFlowClient<T: HttpTransport> {
    transport: T,
    client_id: String,
    client_secret: Option<Secret>,
    base_url: String,
}

impl DeviceFlowClient<UreqTransport> {
    pub fn new(
        client_id: impl Into<String>,
        client_secret: Option<Secret>,
    ) -> Result<Self, GithubError> {
        Ok(Self::with_transport(
            client_id,
            client_secret,
            "https://github.com",
            UreqTransport::new()?,
        ))
    }
}

fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

impl<T: HttpTransport> DeviceFlowClient<T> {
    pub fn with_transport(
        client_id: impl Into<String>,
        client_secret: Option<Secret>,
        base_url: impl Into<String>,
        transport: T,
    ) -> Self {
        Self {
            transport,
            client_id: client_id.into(),
            client_secret,
            base_url: base_url.into(),
        }
    }

    fn post_form(&self, path: &str, form: &[(&str, &str)]) -> Result<Value, GithubError> {
        let body = form
            .iter()
            .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
            .collect::<Vec<_>>()
            .join("&");
        let response = self.transport.send(HttpRequest {
            method: "POST".to_string(),
            url: format!("{}{}", self.base_url.trim_end_matches('/'), path),
            headers: vec![
                ("accept".to_string(), "application/json".to_string()),
                (
                    "content-type".to_string(),
                    "application/x-www-form-urlencoded".to_string(),
                ),
                ("user-agent".to_string(), USER_AGENT.to_string()),
            ],
            body: body.into_bytes(),
        })?;
        if response.status != 200 {
            let meta = GithubResponseMeta {
                remaining: response
                    .header("x-ratelimit-remaining")
                    .and_then(|value| value.parse().ok()),
                retry_after_seconds: response
                    .header("retry-after")
                    .and_then(|value| value.parse().ok()),
                reset_at: None,
                message: String::from_utf8_lossy(&response.body)
                    .chars()
                    .take(300)
                    .collect(),
            };
            let kind =
                classify_response(response.status, &meta).unwrap_or(GithubFailureKind::Other);
            return Err(github_error(kind, &meta));
        }
        response.json()
    }

    /// Requests a user code the operator enters at the GitHub verification URL.
    pub fn request_device_code(&self, scope: &str) -> Result<DeviceCode, GithubError> {
        let value = self.post_form(
            "/login/device/code",
            &[("client_id", &self.client_id), ("scope", scope)],
        )?;
        if let Some(error) = value.get("error").and_then(|error| error.as_str()) {
            return Err(GithubError::Authorization {
                message: error.to_string(),
            });
        }
        let field = |name: &str| -> Result<String, GithubError> {
            value
                .get(name)
                .and_then(|field| field.as_str())
                .map(|field| field.to_string())
                .ok_or_else(|| GithubError::Service {
                    message: format!("device code response missing `{name}`"),
                })
        };
        Ok(DeviceCode {
            device_code: field("device_code")?,
            user_code: field("user_code")?,
            verification_uri: field("verification_uri")?,
            expires_in: value
                .get("expires_in")
                .and_then(|v| v.as_u64())
                .unwrap_or(900),
            interval: value.get("interval").and_then(|v| v.as_u64()).unwrap_or(5),
        })
    }

    /// Polls once. The caller waits `interval` seconds between polls and
    /// increases the interval by 5 seconds on `SlowDown`.
    pub fn poll_once(&self, device_code: &str) -> Result<PollOutcome, GithubError> {
        let mut form = vec![
            ("client_id", self.client_id.as_str()),
            ("device_code", device_code),
            ("grant_type", DEVICE_GRANT),
        ];
        let client_secret = self.client_secret.as_ref().map(|secret| secret.expose());
        if let Some(secret) = client_secret {
            form.push(("client_secret", secret));
        }
        let value = self.post_form("/login/oauth/access_token", &form)?;
        if let Some(token) = value.get("access_token").and_then(|token| token.as_str()) {
            return Ok(PollOutcome::Authorized {
                token: Secret::new(token),
                scope: value
                    .get("scope")
                    .and_then(|scope| scope.as_str())
                    .unwrap_or_default()
                    .to_string(),
            });
        }
        match value
            .get("error")
            .and_then(|error| error.as_str())
            .unwrap_or("unknown")
        {
            "authorization_pending" => Ok(PollOutcome::Pending),
            "slow_down" => Ok(PollOutcome::SlowDown),
            "access_denied" => Ok(PollOutcome::Denied),
            "expired_token" => Ok(PollOutcome::Expired),
            other => Err(GithubError::Service {
                message: format!("device flow error: {other}"),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github_http::{HttpResponse, HttpTransport};
    use serde_json::json;
    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeTransport {
        responses: Mutex<VecDeque<HttpResponse>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl FakeTransport {
        fn with(responses: Vec<HttpResponse>) -> Self {
            Self {
                responses: Mutex::new(responses.into_iter().collect()),
                requests: Mutex::new(Vec::new()),
            }
        }
    }

    impl HttpTransport for FakeTransport {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, GithubError> {
            self.requests.lock().unwrap().push(request);
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| GithubError::Service {
                    message: "no fake response queued".to_string(),
                })
        }
    }

    fn json_response(value: Value) -> HttpResponse {
        HttpResponse {
            status: 200,
            headers: HashMap::new(),
            body: serde_json::to_vec(&value).unwrap(),
        }
    }

    #[test]
    fn device_code_request_encodes_scope_and_parses_response() {
        let transport = FakeTransport::with(vec![json_response(json!({
            "device_code": "dev-code",
            "user_code": "ABCD-1234",
            "verification_uri": "https://github.com/login/device",
            "expires_in": 900,
            "interval": 5
        }))]);
        let client =
            DeviceFlowClient::with_transport("client-123", None, "https://github.test", transport);
        let code = client.request_device_code("repo read:user").unwrap();
        assert_eq!(code.user_code, "ABCD-1234");
        assert_eq!(code.interval, 5);

        let requests = client.transport.requests.lock().unwrap();
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].url, "https://github.test/login/device/code");
        let body = String::from_utf8(requests[0].body.clone()).unwrap();
        assert!(body.contains("client_id=client-123"));
        assert!(body.contains("scope=repo%20read%3Auser"));
    }

    #[test]
    fn polling_maps_pending_slow_down_and_success() {
        let transport = FakeTransport::with(vec![
            json_response(json!({ "error": "authorization_pending" })),
            json_response(json!({ "error": "slow_down" })),
            json_response(json!({ "access_token": "gho_test", "scope": "repo,read:user" })),
        ]);
        let client = DeviceFlowClient::with_transport(
            "client-123",
            Some(Secret::new("shh")),
            "https://github.test",
            transport,
        );
        assert_eq!(client.poll_once("dev").unwrap(), PollOutcome::Pending);
        assert_eq!(client.poll_once("dev").unwrap(), PollOutcome::SlowDown);
        match client.poll_once("dev").unwrap() {
            PollOutcome::Authorized { token, scope } => {
                assert_eq!(token.expose(), "gho_test");
                assert_eq!(scope, "repo,read:user");
            }
            other => panic!("expected authorized, got {other:?}"),
        }
        let requests = client.transport.requests.lock().unwrap();
        let body = String::from_utf8(requests[0].body.clone()).unwrap();
        assert!(body.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"));
        assert!(body.contains("client_secret=shh"));
    }

    #[test]
    fn denial_and_expiry_are_distinct_from_errors() {
        let transport = FakeTransport::with(vec![
            json_response(json!({ "error": "access_denied" })),
            json_response(json!({ "error": "expired_token" })),
        ]);
        let client =
            DeviceFlowClient::with_transport("client-123", None, "https://github.test", transport);
        assert_eq!(client.poll_once("dev").unwrap(), PollOutcome::Denied);
        assert_eq!(client.poll_once("dev").unwrap(), PollOutcome::Expired);
    }

    #[test]
    fn server_failures_are_classified() {
        let transport = FakeTransport::with(vec![HttpResponse {
            status: 503,
            headers: HashMap::new(),
            body: b"unavailable".to_vec(),
        }]);
        let client =
            DeviceFlowClient::with_transport("client-123", None, "https://github.test", transport);
        assert!(matches!(
            client.request_device_code("repo"),
            Err(GithubError::Service { .. })
        ));
    }
}
