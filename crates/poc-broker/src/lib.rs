//! Rivet GitHub authorization broker.
//!
//! The broker is the only component that holds long-lived student GitHub
//! credentials. It has its own database, its own credential-store namespace,
//! its own operator tokens, and its own audit trail. The operator application
//! talks to it with a per-operator bearer token and never receives stored
//! student tokens except through a one-time, short-lived Git lease.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use poc_adapters::github::{GithubClient, GithubUserInfo};
use poc_adapters::secrets::{CredentialStore, Secret};
use poc_adapters::{DeviceCode, DeviceFlowClient, GithubError, PollOutcome, UreqTransport};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path as FsPath;
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, Instant};
use thiserror::Error;

pub const BROKER_CREDENTIAL_SERVICE: &str = "github";

// --------------------------------------------------------------------- errors

#[derive(Debug, Error)]
pub enum BrokerError {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("unavailable: {0}")]
    Unavailable(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

impl IntoResponse for BrokerError {
    fn into_response(self) -> Response {
        let status = match &self {
            BrokerError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            BrokerError::Forbidden(_) => StatusCode::FORBIDDEN,
            BrokerError::Conflict(_) => StatusCode::CONFLICT,
            BrokerError::NotFound(_) => StatusCode::NOT_FOUND,
            BrokerError::BadRequest(_) => StatusCode::BAD_REQUEST,
            BrokerError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(json!({ "error": self.to_string() }))).into_response()
    }
}

// ---------------------------------------------------------------------- store

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BrokerStudent {
    pub student_id: String,
    pub github_account_id: String,
    pub github_login: String,
    pub authorization_status: String,
    pub scopes: String,
    pub credential_ref: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AuditEntry {
    pub id: i64,
    pub operator_id: Option<String>,
    pub student_id: Option<String>,
    pub project_id: Option<String>,
    pub repository: Option<String>,
    pub operation: String,
    pub outcome: String,
    pub detail: String,
    pub created_at: DateTime<Utc>,
}

pub struct Broker {
    conn: Mutex<Connection>,
}

fn parse_time(value: &str) -> Result<DateTime<Utc>, BrokerError> {
    DateTime::parse_from_rfc3339(value)
        .map(|time| time.with_timezone(&Utc))
        .map_err(|error| {
            BrokerError::Database(rusqlite::Error::InvalidColumnType(
                0,
                format!("timestamp: {error}"),
                rusqlite::types::Type::Text,
            ))
        })
}

fn parse_time_sql(value: &str) -> rusqlite::Result<DateTime<Utc>> {
    parse_time(value).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
    })
}

fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Broker {
    pub fn open(path: impl AsRef<FsPath>) -> Result<Self, BrokerError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(StdDuration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let broker = Self {
            conn: Mutex::new(conn),
        };
        broker.migrate()?;
        Ok(broker)
    }

    pub fn open_in_memory() -> Result<Self, BrokerError> {
        let broker = Self {
            conn: Mutex::new(Connection::open_in_memory()?),
        };
        broker.migrate()?;
        Ok(broker)
    }

    fn conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, BrokerError> {
        self.conn
            .lock()
            .map_err(|_| BrokerError::Unavailable("broker lock poisoned".to_string()))
    }

    pub fn migrate(&self) -> Result<(), BrokerError> {
        let conn = self.conn()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS broker_operators (
                operator_id TEXT PRIMARY KEY,
                token_hash TEXT NOT NULL UNIQUE,
                created_at TEXT NOT NULL,
                disabled INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS broker_students (
                student_id TEXT PRIMARY KEY,
                github_account_id TEXT NOT NULL,
                github_login TEXT NOT NULL DEFAULT '',
                authorization_status TEXT NOT NULL DEFAULT 'not_authorized',
                scopes TEXT NOT NULL DEFAULT '',
                credential_ref TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS broker_repository_grants (
                student_id TEXT NOT NULL,
                repository TEXT NOT NULL,
                repository_id TEXT NOT NULL,
                owner_account_id TEXT NOT NULL,
                granted_by TEXT NOT NULL,
                created_at TEXT NOT NULL,
                PRIMARY KEY (student_id, repository_id)
             );
             CREATE TABLE IF NOT EXISTS broker_audit (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                operator_id TEXT,
                student_id TEXT,
                project_id TEXT,
                repository TEXT,
                operation TEXT NOT NULL,
                outcome TEXT NOT NULL,
                detail TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_broker_audit_student ON broker_audit(student_id, id);",
        )?;
        Ok(())
    }

    /// Creates (or rotates) an operator token. Returned once; only its hash is
    /// stored.
    pub fn create_operator_token(&self, operator_id: &str) -> Result<String, BrokerError> {
        if operator_id.trim().is_empty() {
            return Err(BrokerError::BadRequest("operator id required".to_string()));
        }
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO broker_operators (operator_id, token_hash, created_at, disabled)
             VALUES (?1, ?2, ?3, 0)
             ON CONFLICT(operator_id) DO UPDATE SET
                token_hash = excluded.token_hash, disabled = 0",
            params![operator_id, hash_token(&token), Utc::now().to_rfc3339()],
        )?;
        Ok(token)
    }

    pub fn authenticate(&self, token: &str) -> Result<Option<String>, BrokerError> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                "SELECT operator_id FROM broker_operators
                 WHERE token_hash = ?1 AND disabled = 0",
                [hash_token(token)],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn disable_operator(&self, operator_id: &str) -> Result<bool, BrokerError> {
        let conn = self.conn()?;
        Ok(conn.execute(
            "UPDATE broker_operators SET disabled = 1 WHERE operator_id = ?1",
            [operator_id],
        )? > 0)
    }

    pub fn student(&self, student_id: &str) -> Result<Option<BrokerStudent>, BrokerError> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                "SELECT student_id, github_account_id, github_login, authorization_status,
                        scopes, credential_ref, created_at, updated_at
                 FROM broker_students WHERE student_id = ?1",
                [student_id],
                |row| {
                    Ok(BrokerStudent {
                        student_id: row.get(0)?,
                        github_account_id: row.get(1)?,
                        github_login: row.get(2)?,
                        authorization_status: row.get(3)?,
                        scopes: row.get(4)?,
                        credential_ref: row.get(5)?,
                        created_at: parse_time_sql(&row.get::<_, String>(6)?)?,
                        updated_at: parse_time_sql(&row.get::<_, String>(7)?)?,
                    })
                },
            )
            .optional()?)
    }

    /// Binds a student to the account proven by an authenticated `GET /user`.
    /// A different account is a conflict: reassignment is an explicit,
    /// audited operator action.
    pub fn bind_authenticated_account(
        &self,
        student_id: &str,
        github_account_id: &str,
        github_login: &str,
    ) -> Result<BrokerStudent, BrokerError> {
        if student_id.trim().is_empty()
            || github_account_id.is_empty()
            || !github_account_id.chars().all(|c| c.is_ascii_digit())
        {
            return Err(BrokerError::BadRequest(
                "student_id and numeric github_account_id are required".to_string(),
            ));
        }
        if let Some(existing) = self.student(student_id)? {
            if existing.github_account_id != github_account_id {
                return Err(BrokerError::Conflict(format!(
                    "student {student_id} is already bound to GitHub account {}",
                    existing.github_account_id
                )));
            }
            let conn = self.conn()?;
            conn.execute(
                "UPDATE broker_students SET github_login = ?2, updated_at = ?3
                 WHERE student_id = ?1",
                params![student_id, github_login, Utc::now().to_rfc3339()],
            )?;
            drop(conn);
            return self
                .student(student_id)?
                .ok_or_else(|| BrokerError::NotFound(student_id.to_string()));
        }
        let now = Utc::now().to_rfc3339();
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO broker_students
                (student_id, github_account_id, github_login, authorization_status, scopes,
                 credential_ref, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'not_authorized', '', NULL, ?4, ?4)",
            params![student_id, github_account_id, github_login, now],
        )?;
        drop(conn);
        self.student(student_id)?
            .ok_or_else(|| BrokerError::NotFound(student_id.to_string()))
    }

    /// Explicit, audited reassignment of a student to another GitHub account.
    pub fn reassign_student(
        &self,
        student_id: &str,
        new_account_id: &str,
        new_login: &str,
        operator_id: &str,
        reason: &str,
    ) -> Result<BrokerStudent, BrokerError> {
        if reason.trim().is_empty() {
            return Err(BrokerError::BadRequest(
                "reassignment requires a reason".to_string(),
            ));
        }
        let existing = self
            .student(student_id)?
            .ok_or_else(|| BrokerError::NotFound(format!("student {student_id} not registered")))?;
        if existing.github_account_id == new_account_id {
            return self.bind_authenticated_account(student_id, new_account_id, new_login);
        }
        let conn = self.conn()?;
        conn.execute(
            "UPDATE broker_students
             SET github_account_id = ?2, github_login = ?3, authorization_status = 'not_authorized',
                 scopes = '', credential_ref = NULL, updated_at = ?4
             WHERE student_id = ?1",
            params![
                student_id,
                new_account_id,
                new_login,
                Utc::now().to_rfc3339()
            ],
        )?;
        conn.execute(
            "INSERT INTO broker_audit
                (operator_id, student_id, operation, outcome, detail, created_at)
             VALUES (?1, ?2, 'reassign_account', 'ok', ?3, ?4)",
            params![
                operator_id,
                student_id,
                format!(
                    "{} -> {} ({})",
                    existing.github_account_id, new_account_id, reason
                ),
                Utc::now().to_rfc3339()
            ],
        )?;
        drop(conn);
        self.student(student_id)?
            .ok_or_else(|| BrokerError::NotFound(student_id.to_string()))
    }

    pub fn set_authorized(
        &self,
        student_id: &str,
        scopes: &str,
        credential_ref: &str,
    ) -> Result<(), BrokerError> {
        let conn = self.conn()?;
        conn.execute(
            "UPDATE broker_students
             SET authorization_status = 'authorized', scopes = ?2, credential_ref = ?3,
                 updated_at = ?4
             WHERE student_id = ?1",
            params![student_id, scopes, credential_ref, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn set_status(&self, student_id: &str, status: &str) -> Result<(), BrokerError> {
        let conn = self.conn()?;
        conn.execute(
            "UPDATE broker_students SET authorization_status = ?2, updated_at = ?3
             WHERE student_id = ?1",
            params![student_id, status, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn grant_repository(
        &self,
        student_id: &str,
        repository: &str,
        repository_id: &str,
        owner_account_id: &str,
        granted_by: &str,
    ) -> Result<(), BrokerError> {
        if self.student(student_id)?.is_none() {
            return Err(BrokerError::NotFound(format!(
                "student {student_id} is not registered with the broker"
            )));
        }
        if repository_id.is_empty()
            || owner_account_id.is_empty()
            || !repository_id.chars().all(|c| c.is_ascii_digit())
            || !owner_account_id.chars().all(|c| c.is_ascii_digit())
        {
            return Err(BrokerError::BadRequest(
                "repository_id and owner_account_id must be numeric GitHub ids".to_string(),
            ));
        }
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO broker_repository_grants
                (student_id, repository, repository_id, owner_account_id, granted_by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(student_id, repository_id) DO UPDATE SET
                repository = excluded.repository,
                owner_account_id = excluded.owner_account_id,
                granted_by = excluded.granted_by",
            params![
                student_id,
                repository,
                repository_id,
                owner_account_id,
                granted_by,
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(())
    }

    /// A grant matches only when the repository name, immutable repository id,
    /// and owner account id all agree.
    pub fn has_grant(
        &self,
        student_id: &str,
        repository: &str,
        repository_id: &str,
        owner_account_id: &str,
    ) -> Result<bool, BrokerError> {
        let conn = self.conn()?;
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM broker_repository_grants
             WHERE student_id = ?1 AND repository = ?2 AND repository_id = ?3
               AND owner_account_id = ?4)",
            params![student_id, repository, repository_id, owner_account_id],
            |row| row.get(0),
        )?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn audit(
        &self,
        operator_id: Option<&str>,
        student_id: Option<&str>,
        project_id: Option<&str>,
        repository: Option<&str>,
        operation: &str,
        outcome: &str,
        detail: &str,
    ) -> Result<(), BrokerError> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO broker_audit
                (operator_id, student_id, project_id, repository, operation, outcome,
                 detail, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                operator_id,
                student_id,
                project_id,
                repository,
                operation,
                outcome,
                poc_core::redaction::redact_secrets(detail),
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(())
    }

    pub fn list_audit(
        &self,
        student_id: &str,
        limit: usize,
    ) -> Result<Vec<AuditEntry>, BrokerError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, operator_id, student_id, project_id, repository, operation, outcome,
                    detail, created_at
             FROM broker_audit WHERE student_id = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let entries = stmt
            .query_map(params![student_id, limit as i64], |row| {
                Ok(AuditEntry {
                    id: row.get(0)?,
                    operator_id: row.get(1)?,
                    student_id: row.get(2)?,
                    project_id: row.get(3)?,
                    repository: row.get(4)?,
                    operation: row.get(5)?,
                    outcome: row.get(6)?,
                    detail: row.get(7)?,
                    created_at: parse_time_sql(&row.get::<_, String>(8)?)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<AuditEntry>>>()?;
        Ok(entries)
    }
}

// -------------------------------------------------------------------- device

/// Device-flow seam so the broker can be tested without GitHub or network.
pub trait DeviceFlowProvider: Send + Sync {
    fn start(&self) -> Result<DeviceCode, GithubError>;
    fn poll(&self, device_code: &str) -> Result<PollOutcome, GithubError>;
}

pub struct LiveDeviceFlow {
    client: DeviceFlowClient<UreqTransport>,
}

impl LiveDeviceFlow {
    pub fn new(
        client_id: impl Into<String>,
        client_secret: Option<Secret>,
    ) -> Result<Self, String> {
        let client = DeviceFlowClient::new(client_id, client_secret).map_err(|e| e.to_string())?;
        Ok(Self { client })
    }

    pub fn from_env() -> Result<Option<Self>, String> {
        let Ok(client_id) = std::env::var("RIVET_GITHUB_APP_CLIENT_ID") else {
            return Ok(None);
        };
        let client_secret = std::env::var("RIVET_GITHUB_APP_CLIENT_SECRET")
            .ok()
            .map(Secret::new);
        Self::new(client_id, client_secret).map(Some)
    }
}

impl DeviceFlowProvider for LiveDeviceFlow {
    fn start(&self) -> Result<DeviceCode, GithubError> {
        self.client.request_device_code("repo read:user")
    }

    fn poll(&self, device_code: &str) -> Result<PollOutcome, GithubError> {
        self.client.poll_once(device_code)
    }
}

/// Resolves the account actually proven by a user access token. This is the
/// authority for student binding, not a public username lookup.
pub trait AccountVerifier: Send + Sync {
    fn authenticated_account(&self, token: &Secret) -> Result<GithubUserInfo, GithubError>;
}

pub struct LiveAccountVerifier;

impl AccountVerifier for LiveAccountVerifier {
    fn authenticated_account(&self, token: &Secret) -> Result<GithubUserInfo, GithubError> {
        let client = poc_adapters::HttpGithubClient::new(token.clone())?;
        let viewer = client.viewer()?;
        Ok(GithubUserInfo {
            login: viewer.login,
            id: viewer.id,
            html_url: viewer.html_url,
            name: viewer.name,
        })
    }
}

// --------------------------------------------------------------------- state

#[derive(Clone, Debug)]
pub struct PendingFlow {
    pub operator_id: String,
    pub account_id: String,
    pub project_id: String,
    pub device_code: String,
    pub interval: u64,
    pub expires_at: DateTime<Utc>,
}

pub struct CredentialLease {
    pub operator_id: String,
    pub student_id: String,
    pub repository: String,
    pub expires_at: DateTime<Utc>,
    pub token: Secret,
}

pub struct BrokerState {
    pub broker: Arc<Broker>,
    pub credentials: Arc<dyn CredentialStore>,
    pub device: Option<Arc<dyn DeviceFlowProvider>>,
    pub verifier: Arc<dyn AccountVerifier>,
    pub pending: Mutex<HashMap<String, PendingFlow>>,
    pub leases: Mutex<HashMap<String, CredentialLease>>,
    pub last_github_call: Mutex<HashMap<String, Instant>>,
    /// Minimum delay between GitHub calls per student (0 disables).
    pub github_call_interval: StdDuration,
}

fn authenticate(state: &BrokerState, headers: &HeaderMap) -> Result<String, BrokerError> {
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or_else(|| BrokerError::Unauthorized("operator token required".to_string()))?;
    state
        .broker
        .authenticate(token.trim())?
        .ok_or_else(|| BrokerError::Unauthorized("invalid or disabled operator token".to_string()))
}

fn gate_github(state: &BrokerState, student_id: &str) -> Result<(), BrokerError> {
    if state.github_call_interval.is_zero() {
        return Ok(());
    }
    let mut calls = state
        .last_github_call
        .lock()
        .map_err(|_| BrokerError::Unavailable("rate limiter lock".to_string()))?;
    let now = Instant::now();
    if let Some(last) = calls.get(student_id) {
        if now.duration_since(*last) < state.github_call_interval {
            return Err(BrokerError::Conflict(
                "GitHub call throttled for this student; retry shortly".to_string(),
            ));
        }
    }
    calls.insert(student_id.to_string(), now);
    Ok(())
}

// ----------------------------------------------------------------------- api

pub fn router(state: Arc<BrokerState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route(
            "/v1/students/:student_id/authorize/start",
            post(start_authorization),
        )
        .route(
            "/v1/students/:student_id/authorize/poll",
            post(poll_authorization),
        )
        .route(
            "/v1/students/:student_id/authorization",
            get(authorization_status),
        )
        .route(
            "/v1/students/:student_id/revoke",
            post(revoke_authorization),
        )
        .route(
            "/v1/students/:student_id/git-credential",
            post(create_git_lease),
        )
        .route("/v1/leases/:lease_id/redeem", post(redeem_lease))
        .with_state(state)
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true, "service": "rivet-broker" }))
}

#[derive(Deserialize)]
pub struct StartRequest {
    pub project_id: String,
    pub github_account_id: String,
}

async fn start_authorization(
    State(state): State<Arc<BrokerState>>,
    Path(student_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<StartRequest>,
) -> Result<Json<Value>, BrokerError> {
    let operator = authenticate(&state, &headers)?;
    // A start request may never create or change a binding. The binding is
    // established only from the authenticated account after Device Flow.
    if let Some(existing) = state.broker.student(&student_id)? {
        if existing.github_account_id != body.github_account_id {
            state.broker.audit(
                Some(&operator),
                Some(&student_id),
                Some(&body.project_id),
                None,
                "authorize_start",
                "denied",
                &format!(
                    "requested account {} does not match bound account {}",
                    body.github_account_id, existing.github_account_id
                ),
            )?;
            return Err(BrokerError::Conflict(
                "student is bound to a different GitHub account; complete an audited reassignment first"
                    .to_string(),
            ));
        }
    }
    let device = state.device.as_ref().ok_or_else(|| {
        BrokerError::Unavailable(
            "GitHub App device flow is not configured on this broker".to_string(),
        )
    })?;
    gate_github(&state, &student_id)?;
    let code = device
        .start()
        .map_err(|error| BrokerError::Unavailable(error.to_string()))?;
    let interval = code.interval.max(5);
    state
        .pending
        .lock()
        .map_err(|_| BrokerError::Unavailable("pending lock".into()))?
        .insert(
            student_id.clone(),
            PendingFlow {
                operator_id: operator.clone(),
                account_id: body.github_account_id.clone(),
                project_id: body.project_id.clone(),
                device_code: code.device_code.clone(),
                interval,
                expires_at: Utc::now() + Duration::seconds(code.expires_in as i64),
            },
        );
    state.broker.audit(
        Some(&operator),
        Some(&student_id),
        Some(&body.project_id),
        None,
        "authorize_start",
        "ok",
        "GitHub App device flow started",
    )?;
    Ok(Json(json!({
        "student_id": student_id,
        "github_account_id": body.github_account_id,
        "user_code": code.user_code,
        "verification_uri": code.verification_uri,
        "interval": interval,
        "expires_in": code.expires_in,
    })))
}

async fn poll_authorization(
    State(state): State<Arc<BrokerState>>,
    Path(student_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, BrokerError> {
    let operator = authenticate(&state, &headers)?;
    let pending = state
        .pending
        .lock()
        .map_err(|_| BrokerError::Unavailable("pending lock".into()))?
        .get(&student_id)
        .cloned()
        .ok_or_else(|| BrokerError::NotFound("no authorization in progress".to_string()))?;
    if pending.operator_id != operator {
        return Err(BrokerError::Unauthorized(
            "authorization belongs to another operator".to_string(),
        ));
    }
    if Utc::now() > pending.expires_at {
        state
            .pending
            .lock()
            .map_err(|_| BrokerError::Unavailable("pending lock".into()))?
            .remove(&student_id);
        state.broker.set_status(&student_id, "expired")?;
        state.broker.audit(
            Some(&operator),
            Some(&student_id),
            Some(&pending.project_id),
            None,
            "authorize_poll",
            "expired",
            "device code expired",
        )?;
        return Err(BrokerError::BadRequest("device code expired".to_string()));
    }
    let device = state.device.as_ref().ok_or_else(|| {
        BrokerError::Unavailable(
            "GitHub App device flow is not configured on this broker".to_string(),
        )
    })?;
    gate_github(&state, &student_id)?;
    match device
        .poll(&pending.device_code)
        .map_err(|error| BrokerError::Unavailable(error.to_string()))?
    {
        PollOutcome::Pending => Ok(Json(json!({ "status": "pending" }))),
        PollOutcome::SlowDown => {
            let interval = {
                let mut pending_map = state
                    .pending
                    .lock()
                    .map_err(|_| BrokerError::Unavailable("pending lock".into()))?;
                match pending_map.get_mut(&student_id) {
                    Some(flow) => {
                        flow.interval += 5;
                        flow.interval
                    }
                    None => 10,
                }
            };
            Ok(Json(json!({ "status": "slow_down", "interval": interval })))
        }
        PollOutcome::Authorized { token, scope } => {
            // The token proves an account; a public username lookup does not.
            let account = match state.verifier.authenticated_account(&token) {
                Ok(account) => account,
                Err(error) => {
                    state.broker.audit(
                        Some(&operator),
                        Some(&student_id),
                        Some(&pending.project_id),
                        None,
                        "authorize_poll",
                        "denied",
                        &format!("authenticated account verification failed: {error}"),
                    )?;
                    return Err(BrokerError::Unavailable(format!(
                        "could not verify the authenticated GitHub account: {error}"
                    )));
                }
            };
            if account.id.to_string() != pending.account_id {
                state
                    .pending
                    .lock()
                    .map_err(|_| BrokerError::Unavailable("pending lock".into()))?
                    .remove(&student_id);
                state.broker.audit(
                    Some(&operator),
                    Some(&student_id),
                    Some(&pending.project_id),
                    None,
                    "authorize_poll",
                    "denied",
                    &format!(
                        "authenticated account {} ({}) does not match requested account {}",
                        account.id, account.login, pending.account_id
                    ),
                )?;
                return Err(BrokerError::Conflict(format!(
                    "the authorized GitHub account ({}) does not match the student's recorded account ({})",
                    account.id, pending.account_id
                )));
            }
            if let Err(error) = state.broker.bind_authenticated_account(
                &student_id,
                &account.id.to_string(),
                &account.login,
            ) {
                state
                    .pending
                    .lock()
                    .map_err(|_| BrokerError::Unavailable("pending lock".into()))?
                    .remove(&student_id);
                state.broker.audit(
                    Some(&operator),
                    Some(&student_id),
                    Some(&pending.project_id),
                    None,
                    "authorize_poll",
                    "denied",
                    &error.to_string(),
                )?;
                return Err(error);
            }
            let credential_ref = format!("student:{student_id}:{}", pending.account_id);
            state
                .credentials
                .set(BROKER_CREDENTIAL_SERVICE, &credential_ref, &token)
                .map_err(|error| BrokerError::Unavailable(error.to_string()))?;
            state
                .broker
                .set_authorized(&student_id, &scope, &credential_ref)?;
            state
                .pending
                .lock()
                .map_err(|_| BrokerError::Unavailable("pending lock".into()))?
                .remove(&student_id);
            state.broker.audit(
                Some(&operator),
                Some(&student_id),
                Some(&pending.project_id),
                None,
                "authorize_completed",
                "ok",
                &format!("account {} ({}) scopes: {scope}", account.id, account.login),
            )?;
            Ok(Json(json!({
                "status": "authorized",
                "scopes": scope,
                "github_account_id": account.id.to_string(),
                "github_login": account.login,
            })))
        }
        PollOutcome::Denied => {
            state
                .pending
                .lock()
                .map_err(|_| BrokerError::Unavailable("pending lock".into()))?
                .remove(&student_id);
            state.broker.set_status(&student_id, "denied")?;
            state.broker.audit(
                Some(&operator),
                Some(&student_id),
                Some(&pending.project_id),
                None,
                "authorize_poll",
                "denied",
                "operator/student denied authorization",
            )?;
            Err(BrokerError::BadRequest(
                "authorization was denied".to_string(),
            ))
        }
        PollOutcome::Expired => {
            state
                .pending
                .lock()
                .map_err(|_| BrokerError::Unavailable("pending lock".into()))?
                .remove(&student_id);
            state.broker.set_status(&student_id, "expired")?;
            state.broker.audit(
                Some(&operator),
                Some(&student_id),
                Some(&pending.project_id),
                None,
                "authorize_poll",
                "expired",
                "device code expired",
            )?;
            Err(BrokerError::BadRequest("device code expired".to_string()))
        }
    }
}

async fn authorization_status(
    State(state): State<Arc<BrokerState>>,
    Path(student_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, BrokerError> {
    let operator = authenticate(&state, &headers)?;
    let student = state
        .broker
        .student(&student_id)?
        .ok_or_else(|| BrokerError::NotFound(format!("student {student_id} not registered")))?;
    let credential_present = match student.credential_ref.as_deref() {
        Some(reference) => state
            .credentials
            .get(BROKER_CREDENTIAL_SERVICE, reference)
            .map_err(|error| BrokerError::Unavailable(error.to_string()))?
            .is_some(),
        None => false,
    };
    state.broker.audit(
        Some(&operator),
        Some(&student_id),
        None,
        None,
        "authorization_status",
        "ok",
        "metadata read",
    )?;
    Ok(Json(json!({
        "student_id": student.student_id,
        "github_account_id": student.github_account_id,
        "authorization_status": student.authorization_status,
        "scopes": student.scopes,
        "credential_present": credential_present,
        "updated_at": student.updated_at,
    })))
}

async fn revoke_authorization(
    State(state): State<Arc<BrokerState>>,
    Path(student_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, BrokerError> {
    let operator = authenticate(&state, &headers)?;
    let student = state
        .broker
        .student(&student_id)?
        .ok_or_else(|| BrokerError::NotFound(format!("student {student_id} not registered")))?;
    if let Some(reference) = student.credential_ref.as_deref() {
        state
            .credentials
            .delete(BROKER_CREDENTIAL_SERVICE, reference)
            .map_err(|error| BrokerError::Unavailable(error.to_string()))?;
    }
    state.broker.set_status(&student_id, "revoked")?;
    state.broker.audit(
        Some(&operator),
        Some(&student_id),
        None,
        None,
        "revoke",
        "ok",
        "authorization revoked",
    )?;
    Ok(Json(json!({ "status": "revoked" })))
}

#[derive(Deserialize)]
pub struct LeaseRequest {
    pub project_id: String,
    pub repository: String,
    pub repository_id: String,
    pub owner_account_id: String,
}

async fn create_git_lease(
    State(state): State<Arc<BrokerState>>,
    Path(student_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<LeaseRequest>,
) -> Result<Json<Value>, BrokerError> {
    let operator = authenticate(&state, &headers)?;
    let student = state
        .broker
        .student(&student_id)?
        .ok_or_else(|| BrokerError::NotFound(format!("student {student_id} not registered")))?;
    if student.authorization_status != "authorized" {
        state.broker.audit(
            Some(&operator),
            Some(&student_id),
            Some(&body.project_id),
            Some(&body.repository),
            "git_lease_create",
            "denied",
            "student is not authorized",
        )?;
        return Err(BrokerError::Conflict(
            "student is not authorized".to_string(),
        ));
    }
    if !state.broker.has_grant(
        &student_id,
        &body.repository,
        &body.repository_id,
        &body.owner_account_id,
    )? {
        state.broker.audit(
            Some(&operator),
            Some(&student_id),
            Some(&body.project_id),
            Some(&body.repository),
            "git_lease_create",
            "denied",
            &format!(
                "repository {}/{} (id {}, owner {}) is not granted to this student",
                body.repository, body.repository_id, body.owner_account_id, body.repository
            ),
        )?;
        return Err(BrokerError::Forbidden(
            "repository is not granted to this student".to_string(),
        ));
    }
    let reference = student
        .credential_ref
        .ok_or_else(|| BrokerError::Conflict("no stored credential".to_string()))?;
    let token = state
        .credentials
        .get(BROKER_CREDENTIAL_SERVICE, &reference)
        .map_err(|error| BrokerError::Unavailable(error.to_string()))?
        .ok_or_else(|| BrokerError::Conflict("stored credential is missing".to_string()))?;
    let lease_id = format!("lease-{}", uuid::Uuid::new_v4().simple());
    let expires_at = Utc::now() + Duration::minutes(2);
    state
        .leases
        .lock()
        .map_err(|_| BrokerError::Unavailable("lease lock".into()))?
        .insert(
            lease_id.clone(),
            CredentialLease {
                operator_id: operator.clone(),
                student_id: student_id.clone(),
                repository: body.repository.clone(),
                expires_at,
                token,
            },
        );
    state.broker.audit(
        Some(&operator),
        Some(&student_id),
        Some(&body.project_id),
        Some(&body.repository),
        "git_lease_create",
        "ok",
        "short-lived credential lease issued",
    )?;
    Ok(Json(
        json!({ "lease_id": lease_id, "expires_at": expires_at }),
    ))
}

async fn redeem_lease(
    State(state): State<Arc<BrokerState>>,
    Path(lease_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, BrokerError> {
    let operator = authenticate(&state, &headers)?;
    let lease = state
        .leases
        .lock()
        .map_err(|_| BrokerError::Unavailable("lease lock".into()))?
        .remove(&lease_id)
        .ok_or_else(|| BrokerError::NotFound("lease not found or already redeemed".to_string()))?;
    if lease.expires_at < Utc::now() || lease.operator_id != operator {
        state.broker.audit(
            Some(&operator),
            Some(&lease.student_id),
            None,
            Some(&lease.repository),
            "git_lease_redeem",
            "denied",
            "lease expired or belongs to another operator",
        )?;
        return Err(BrokerError::Unauthorized(
            "lease expired or belongs to another operator".to_string(),
        ));
    }
    state.broker.audit(
        Some(&operator),
        Some(&lease.student_id),
        None,
        Some(&lease.repository),
        "git_lease_redeem",
        "ok",
        "one-time lease redeemed",
    )?;
    Ok(Json(json!({
        "username": "x-access-token",
        "password": lease.token.expose(),
        "expires_at": lease.expires_at,
    })))
}

// --------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State as AxumState;
    use axum::http::HeaderValue;
    use poc_adapters::MemoryCredentialStore;
    use std::collections::VecDeque;

    struct MockDevice {
        code: DeviceCode,
        outcomes: Mutex<VecDeque<PollOutcome>>,
    }

    impl MockDevice {
        fn new(outcomes: Vec<PollOutcome>) -> Self {
            Self {
                code: DeviceCode {
                    device_code: "device-code".to_string(),
                    user_code: "ABCD-1234".to_string(),
                    verification_uri: "https://github.com/login/device".to_string(),
                    expires_in: 900,
                    interval: 5,
                },
                outcomes: Mutex::new(outcomes.into_iter().collect()),
            }
        }
    }

    impl DeviceFlowProvider for MockDevice {
        fn start(&self) -> Result<DeviceCode, GithubError> {
            Ok(self.code.clone())
        }

        fn poll(&self, _device_code: &str) -> Result<PollOutcome, GithubError> {
            Ok(self
                .outcomes
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(PollOutcome::Pending))
        }
    }

    struct MockVerifier {
        account: GithubUserInfo,
    }

    impl AccountVerifier for MockVerifier {
        fn authenticated_account(&self, _token: &Secret) -> Result<GithubUserInfo, GithubError> {
            Ok(self.account.clone())
        }
    }

    fn account(id: u64, login: &str) -> GithubUserInfo {
        GithubUserInfo {
            login: login.to_string(),
            id,
            html_url: format!("https://github.com/{login}"),
            name: None,
        }
    }

    fn state_with_account(
        device: MockDevice,
        account: GithubUserInfo,
    ) -> (Arc<BrokerState>, Arc<MemoryCredentialStore>) {
        let broker = Arc::new(Broker::open_in_memory().unwrap());
        let credentials = Arc::new(MemoryCredentialStore::new());
        let state = Arc::new(BrokerState {
            broker,
            credentials: credentials.clone(),
            device: Some(Arc::new(device)),
            verifier: Arc::new(MockVerifier { account }),
            pending: Mutex::new(HashMap::new()),
            leases: Mutex::new(HashMap::new()),
            last_github_call: Mutex::new(HashMap::new()),
            github_call_interval: StdDuration::ZERO,
        });
        (state, credentials)
    }

    fn state(device: MockDevice) -> (Arc<BrokerState>, Arc<MemoryCredentialStore>) {
        state_with_account(device, account(424242, "student-024"))
    }

    fn auth_headers(state: &BrokerState, operator: &str) -> HeaderMap {
        let token = state.broker.create_operator_token(operator).unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        headers
    }

    #[test]
    fn operator_tokens_authenticate_independently_and_can_be_disabled() {
        let broker = Broker::open_in_memory().unwrap();
        let token_a = broker.create_operator_token("operator-a").unwrap();
        let token_b = broker.create_operator_token("operator-b").unwrap();
        assert_ne!(token_a, token_b);
        assert_eq!(
            broker.authenticate(&token_a).unwrap().as_deref(),
            Some("operator-a")
        );
        assert_eq!(
            broker.authenticate(&token_b).unwrap().as_deref(),
            Some("operator-b")
        );
        assert!(broker.authenticate("wrong").unwrap().is_none());
        broker.disable_operator("operator-a").unwrap();
        assert!(broker.authenticate(&token_a).unwrap().is_none());
    }

    #[test]
    fn a_student_cannot_be_rebound_to_a_different_account() {
        let broker = Broker::open_in_memory().unwrap();
        broker
            .bind_authenticated_account("student-1", "424242", "one")
            .unwrap();
        // Same account with a renamed login is fine.
        broker
            .bind_authenticated_account("student-1", "424242", "renamed")
            .unwrap();
        let error = broker
            .bind_authenticated_account("student-1", "999999", "two")
            .unwrap_err();
        assert!(matches!(error, BrokerError::Conflict(_)));
    }

    #[tokio::test]
    async fn device_flow_authorizes_a_student_and_audits_every_step() {
        let (state, credentials) = state(MockDevice::new(vec![
            PollOutcome::Pending,
            PollOutcome::Authorized {
                token: Secret::new("ghu_student_token"),
                scope: "repo,read:user".to_string(),
            },
        ]));
        let headers = auth_headers(&state, "operator-a");

        let started = start_authorization(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
            Json(StartRequest {
                project_id: "proj-1".to_string(),
                github_account_id: "424242".to_string(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(started.0["user_code"], "ABCD-1234");

        let pending = poll_authorization(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
        )
        .await
        .unwrap();
        assert_eq!(pending.0["status"], "pending");

        let authorized = poll_authorization(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
        )
        .await
        .unwrap();
        assert_eq!(authorized.0["status"], "authorized");
        assert!(credentials
            .get(BROKER_CREDENTIAL_SERVICE, "student:student-1:424242")
            .unwrap()
            .is_some());
        let student = state.broker.student("student-1").unwrap().unwrap();
        assert_eq!(student.authorization_status, "authorized");
        assert_eq!(student.scopes, "repo,read:user");

        let audit = state.broker.list_audit("student-1", 20).unwrap();
        assert!(audit
            .iter()
            .any(|entry| entry.operation == "authorize_start"));
        assert!(audit
            .iter()
            .any(|entry| entry.operation == "authorize_completed"));
    }

    #[tokio::test]
    async fn repository_grants_are_required_for_git_leases() {
        let (state, _) = state(MockDevice::new(vec![]));
        let headers = auth_headers(&state, "operator-a");
        state
            .broker
            .bind_authenticated_account("student-1", "424242", "student-024")
            .unwrap();
        state
            .broker
            .set_authorized("student-1", "repo", "student:student-1:424242")
            .unwrap();
        state
            .credentials
            .set(
                BROKER_CREDENTIAL_SERVICE,
                "student:student-1:424242",
                &Secret::new("ghu_token"),
            )
            .unwrap();

        let denied = create_git_lease(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
            Json(LeaseRequest {
                project_id: "proj-1".to_string(),
                repository: "student-1/repo".to_string(),
                repository_id: "12345".to_string(),
                owner_account_id: "424242".to_string(),
            }),
        )
        .await;
        assert!(matches!(denied, Err(BrokerError::Forbidden(_))));

        state
            .broker
            .grant_repository(
                "student-1",
                "student-1/repo",
                "12345",
                "424242",
                "operator-a",
            )
            .unwrap();

        // A repository name alone is not enough: the immutable ids must match.
        let wrong_id = create_git_lease(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
            Json(LeaseRequest {
                project_id: "proj-1".to_string(),
                repository: "student-1/repo".to_string(),
                repository_id: "99999".to_string(),
                owner_account_id: "424242".to_string(),
            }),
        )
        .await;
        assert!(matches!(wrong_id, Err(BrokerError::Forbidden(_))));

        let lease = create_git_lease(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
            Json(LeaseRequest {
                project_id: "proj-1".to_string(),
                repository: "student-1/repo".to_string(),
                repository_id: "12345".to_string(),
                owner_account_id: "424242".to_string(),
            }),
        )
        .await
        .unwrap();
        let lease_id = lease.0["lease_id"].as_str().unwrap().to_string();

        let redeemed = redeem_lease(
            AxumState(state.clone()),
            Path(lease_id.clone()),
            headers.clone(),
        )
        .await
        .unwrap();
        assert_eq!(redeemed.0["password"], "ghu_token");
        // Single use.
        let again = redeem_lease(AxumState(state.clone()), Path(lease_id), headers).await;
        assert!(matches!(again, Err(BrokerError::NotFound(_))));
    }

    #[tokio::test]
    async fn missing_operator_token_is_rejected() {
        let (state, _) = state(MockDevice::new(vec![]));
        let result = start_authorization(
            AxumState(state),
            Path("student-1".to_string()),
            HeaderMap::new(),
            Json(StartRequest {
                project_id: "proj-1".to_string(),
                github_account_id: "424242".to_string(),
            }),
        )
        .await;
        assert!(matches!(result, Err(BrokerError::Unauthorized(_))));
    }

    #[tokio::test]
    async fn an_authenticated_account_mismatch_is_refused_and_not_stored() {
        let (state, credentials) = state(MockDevice::new(vec![PollOutcome::Authorized {
            token: Secret::new("ghu_wrong_account"),
            scope: "repo".to_string(),
        }]));
        let headers = auth_headers(&state, "operator-a");
        let _ = start_authorization(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
            Json(StartRequest {
                project_id: "proj-1".to_string(),
                // The public lookup claimed this account, but GET /user proves 424242.
                github_account_id: "111".to_string(),
            }),
        )
        .await
        .unwrap();

        let result = poll_authorization(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers,
        )
        .await;
        assert!(matches!(result, Err(BrokerError::Conflict(_))));
        // Nothing was bound or stored.
        assert!(state.broker.student("student-1").unwrap().is_none());
        assert!(credentials
            .get(BROKER_CREDENTIAL_SERVICE, "student:student-1:111")
            .unwrap()
            .is_none());
        let audit = state.broker.list_audit("student-1", 20).unwrap();
        assert!(audit
            .iter()
            .any(|entry| entry.outcome == "denied" && entry.detail.contains("does not match")));
    }

    #[tokio::test]
    async fn a_username_change_updates_the_login_without_rebinding() {
        let (state, _) = state_with_account(
            MockDevice::new(vec![PollOutcome::Authorized {
                token: Secret::new("ghu_token"),
                scope: "repo".to_string(),
            }]),
            account(424242, "renamed-login"),
        );
        state
            .broker
            .bind_authenticated_account("student-1", "424242", "old-login")
            .unwrap();
        let headers = auth_headers(&state, "operator-a");
        let _ = start_authorization(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
            Json(StartRequest {
                project_id: "proj-1".to_string(),
                github_account_id: "424242".to_string(),
            }),
        )
        .await
        .unwrap();
        let result = poll_authorization(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers,
        )
        .await
        .unwrap();
        assert_eq!(result.0["github_login"], "renamed-login");
        let student = state.broker.student("student-1").unwrap().unwrap();
        assert_eq!(student.github_account_id, "424242");
        assert_eq!(student.github_login, "renamed-login");
    }

    #[tokio::test]
    async fn account_reassignment_is_explicit_and_audited() {
        let (state, _) = state_with_account(
            MockDevice::new(vec![PollOutcome::Authorized {
                token: Secret::new("ghu_two"),
                scope: "repo".to_string(),
            }]),
            account(222, "two"),
        );
        state
            .broker
            .bind_authenticated_account("student-1", "111", "one")
            .unwrap();
        let headers = auth_headers(&state, "operator-a");

        // Without reassignment, a different requested account is refused.
        let refused = start_authorization(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
            Json(StartRequest {
                project_id: "proj-1".to_string(),
                github_account_id: "222".to_string(),
            }),
        )
        .await;
        assert!(matches!(refused, Err(BrokerError::Conflict(_))));

        state
            .broker
            .reassign_student(
                "student-1",
                "222",
                "two",
                "operator-a",
                "student moved accounts",
            )
            .unwrap();
        let audit = state.broker.list_audit("student-1", 20).unwrap();
        assert!(audit
            .iter()
            .any(|entry| entry.operation == "reassign_account"));

        let _ = start_authorization(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
            Json(StartRequest {
                project_id: "proj-1".to_string(),
                github_account_id: "222".to_string(),
            }),
        )
        .await
        .unwrap();
        let result = poll_authorization(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers,
        )
        .await
        .unwrap();
        assert_eq!(result.0["status"], "authorized");
    }
}
