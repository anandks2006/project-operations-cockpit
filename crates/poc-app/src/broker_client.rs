//! HTTP client for the separate `poc-broker` process.
//!
//! Operator tokens are per-operator secrets in the OS credential store. The
//! cockpit receives metadata and opaque, short-lived Git leases. The broker
//! uses the actual GitHub token when forwarding Git traffic.

use crate::settings_service;
use poc_adapters::secrets::{CredentialStore, Secret};
use poc_storage::Storage;
use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum BrokerClientError {
    #[error("broker is not configured; set the broker URL in Settings")]
    NotConfigured,
    #[error("no broker token is stored for this operator")]
    NoToken,
    #[error("broker is unavailable: {0}")]
    Unavailable(String),
    #[error("broker rejected the request: {0}")]
    Unauthorized(String),
    #[error("broker error ({status}): {message}")]
    Broker { status: u16, message: String },
    #[error("local storage error: {0}")]
    Storage(String),
}

pub struct BrokerClient {
    base_url: String,
    operator_token: Secret,
    http: reqwest::Client,
}

fn error_message(value: &Value, fallback: &str) -> String {
    value
        .get("error")
        .and_then(|error| error.as_str())
        .unwrap_or(fallback)
        .to_string()
}

impl BrokerClient {
    pub fn new(base_url: impl Into<String>, operator_token: Secret) -> Self {
        Self {
            base_url: base_url.into(),
            operator_token,
            http: reqwest::Client::new(),
        }
    }

    /// Builds a client from stored configuration, never from caller-supplied
    /// token references.
    pub fn from_config(
        storage: &Storage,
        credentials: &dyn CredentialStore,
        operator_id: &str,
    ) -> Result<Self, BrokerClientError> {
        let base_url = storage
            .get_setting(settings_service::BROKER_URL)
            .map_err(|error| BrokerClientError::Storage(error.to_string()))?
            .ok_or(BrokerClientError::NotConfigured)?;
        let operator_token = credentials
            .get(settings_service::BROKER_CREDENTIAL_SERVICE, operator_id)
            .map_err(|error| BrokerClientError::Storage(error.to_string()))?
            .ok_or(BrokerClientError::NoToken)?;
        Ok(Self::new(base_url, operator_token))
    }

    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, BrokerClientError> {
        let url = format!("{}{}", self.base_url.trim_end_matches('/'), path);
        let mut request = self
            .http
            .request(method, url)
            .timeout(std::time::Duration::from_secs(20))
            .bearer_auth(self.operator_token.expose());
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|error| BrokerClientError::Unavailable(error.to_string()))?;
        let status = response.status();
        let value: Value = response.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(value);
        }
        match status.as_u16() {
            401 | 403 => Err(BrokerClientError::Unauthorized(error_message(
                &value,
                "unauthorized",
            ))),
            502..=504 => Err(BrokerClientError::Unavailable(error_message(
                &value,
                "broker unavailable",
            ))),
            _ => Err(BrokerClientError::Broker {
                status: status.as_u16(),
                message: error_message(&value, "request failed"),
            }),
        }
    }

    pub async fn health(&self) -> Result<Value, BrokerClientError> {
        let url = format!("{}/health", self.base_url.trim_end_matches('/'));
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|error| BrokerClientError::Unavailable(error.to_string()))?;
        if !response.status().is_success() {
            return Err(BrokerClientError::Unavailable(format!(
                "broker health returned {}",
                response.status()
            )));
        }
        response
            .json()
            .await
            .map_err(|error| BrokerClientError::Unavailable(error.to_string()))
    }

    pub async fn start_authorization(
        &self,
        student_id: &str,
        project_id: &str,
        github_account_id: &str,
    ) -> Result<Value, BrokerClientError> {
        self.request(
            reqwest::Method::POST,
            &format!("/v1/students/{student_id}/authorize/start"),
            Some(serde_json::json!({
                "project_id": project_id,
                "github_account_id": github_account_id,
            })),
        )
        .await
    }

    pub async fn poll_authorization(&self, student_id: &str) -> Result<Value, BrokerClientError> {
        self.request(
            reqwest::Method::POST,
            &format!("/v1/students/{student_id}/authorize/poll"),
            None,
        )
        .await
    }

    pub async fn authorization(&self, student_id: &str) -> Result<Value, BrokerClientError> {
        self.request(
            reqwest::Method::GET,
            &format!("/v1/students/{student_id}/authorization"),
            None,
        )
        .await
    }

    pub async fn revoke(&self, student_id: &str) -> Result<Value, BrokerClientError> {
        self.request(
            reqwest::Method::POST,
            &format!("/v1/students/{student_id}/revoke"),
            None,
        )
        .await
    }

    pub async fn create_student_repository(
        &self,
        student_id: &str,
        project_id: &str,
        github_account_id: &str,
        name: &str,
        description: &str,
    ) -> Result<Value, BrokerClientError> {
        self.request(
            reqwest::Method::POST,
            &format!("/v1/students/{student_id}/repositories"),
            Some(serde_json::json!({
                "project_id": project_id, "github_account_id": github_account_id,
                "name": name, "description": description, "private": true
            })),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_git_lease(
        &self,
        student_id: &str,
        project_id: &str,
        repository: &str,
        repository_id: &str,
        owner_account_id: &str,
        write: bool,
    ) -> Result<Secret, BrokerClientError> {
        let lease = self
            .request(
                reqwest::Method::POST,
                &format!("/v2/students/{student_id}/git-lease"),
                Some(serde_json::json!({
                    "project_id": project_id,
                    "repository": repository,
                    "repository_id": repository_id,
                    "owner_account_id": owner_account_id,
                    "write": write,
                })),
            )
            .await?;
        lease
            .get("lease_id")
            .and_then(Value::as_str)
            .filter(|id| {
                id.strip_prefix("lease-").is_some_and(|secret| {
                    secret.len() == 32 && secret.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
            })
            .map(Secret::new)
            .ok_or_else(|| {
                BrokerClientError::Unavailable("broker did not return a valid Git lease".into())
            })
    }

    fn validated_url(&self) -> Result<reqwest::Url, BrokerClientError> {
        let invalid = || BrokerClientError::Storage("invalid broker URL".into());
        let url = reqwest::Url::parse(&self.base_url).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid());
        }
        Ok(url)
    }

    pub fn github_api_url(&self) -> Result<reqwest::Url, BrokerClientError> {
        let mut url = self.validated_url()?;
        url.path_segments_mut()
            .map_err(|_| BrokerClientError::Storage("invalid broker URL".into()))?
            .pop_if_empty()
            .extend(["v2", "github"]);
        Ok(url)
    }

    pub fn git_url(&self, repository: &str) -> Result<reqwest::Url, BrokerClientError> {
        let invalid = || BrokerClientError::Storage("invalid broker Git URL".into());
        let mut url = self.validated_url()?;
        let (owner, name) = repository.split_once('/').ok_or_else(invalid)?;
        if owner.is_empty()
            || !owner
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || matches!(name, "" | "." | "..")
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return Err(invalid());
        }
        url.path_segments_mut()
            .map_err(|_| invalid())?
            .pop_if_empty()
            .extend(["v2", "git", owner, &format!("{name}.git")]);
        Ok(url)
    }
}
