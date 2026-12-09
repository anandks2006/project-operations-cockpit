//! Rivet GitHub authorization broker.
//!
//! The broker is the only component that holds long-lived student GitHub
//! credentials. It has its own database, its own credential-store namespace,
//! its own operator tokens, and its own audit trail. The operator application
//! talks to it with a per-operator bearer token. Git uses an opaque lease
//! presented to the broker, which keeps the upstream token server-side.

mod git_transport;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use poc_adapters::github::{GithubClient, GithubUserInfo};
use poc_adapters::secrets::{CredentialStore, Secret};
use poc_adapters::{DeviceCode, DeviceFlowClient, GithubError, PollOutcome, UreqTransport};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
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

/// Administrator-approved Git access for a specific operator and project.
pub struct GitGrant<'a> {
    pub operator_id: &'a str,
    pub project_id: &'a str,
    pub student_id: &'a str,
    pub repository: &'a str,
    pub repository_id: &'a str,
    pub owner_account_id: &'a str,
    pub write: bool,
}

/// Result of recomputing every audit entry hash. `broken_at` is the id of the
/// first entry whose stored hash or link does not match its contents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AuditVerification {
    pub valid: bool,
    pub entries: usize,
    pub broken_at: Option<i64>,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BrokerBackupReport {
    pub path: String,
    pub integrity: String,
    pub audit_entries: i64,
    pub audit_valid: bool,
}

/// A mismatch between broker database metadata and the OS credential store.
/// These are reported, never silently repaired.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConsistencyIssue {
    MissingCredential {
        student_id: String,
        credential_ref: String,
        status: String,
    },
    MissingCredentialReference {
        student_id: String,
    },
    AuditChainInvalid {
        broken_at: Option<i64>,
        reason: Option<String>,
    },
    DatabaseIntegrity {
        detail: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RestoreReport {
    pub path: String,
    pub integrity: String,
    pub audit_entries: i64,
    pub audit_valid: bool,
    pub issues: Vec<ConsistencyIssue>,
    pub can_restore: bool,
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

fn hex_string(bytes: impl AsRef<[u8]>) -> String {
    bytes
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hash_token(token: &str) -> String {
    hex_string(Sha256::digest(token.as_bytes()))
}

/// Length-prefixed hashing avoids ambiguity between fields (for example an
/// operator id ending in a student id) and makes a tampered audit row detectable.
fn hash_field(hasher: &mut Sha256, value: Option<&str>) {
    match value {
        Some(value) => {
            hasher.update([1u8]);
            hasher.update((value.len() as u64).to_be_bytes());
            hasher.update(value.as_bytes());
        }
        None => hasher.update([0u8]),
    }
}

#[allow(clippy::too_many_arguments)]
fn audit_hash(
    previous_hash: &str,
    operator_id: Option<&str>,
    student_id: Option<&str>,
    project_id: Option<&str>,
    repository: Option<&str>,
    operation: &str,
    outcome: &str,
    detail: &str,
    created_at: &str,
) -> String {
    let mut hasher = Sha256::new();
    hash_field(&mut hasher, Some(previous_hash));
    hash_field(&mut hasher, operator_id);
    hash_field(&mut hasher, student_id);
    hash_field(&mut hasher, project_id);
    hash_field(&mut hasher, repository);
    hash_field(&mut hasher, Some(operation));
    hash_field(&mut hasher, Some(outcome));
    hash_field(&mut hasher, Some(detail));
    hash_field(&mut hasher, Some(created_at));
    hex_string(hasher.finalize())
}

/// Recomputes the hash chain from the first row. A row that was edited after
/// insertion, deleted from the middle, or reordered is reported as invalid.
fn verify_audit_conn(conn: &Connection) -> Result<AuditVerification, BrokerError> {
    let mut stmt = conn.prepare(
        "SELECT id, operator_id, student_id, project_id, repository, operation, outcome,
                detail, previous_hash, entry_hash, created_at
         FROM broker_audit ORDER BY id",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, String>(7)?,
            row.get::<_, Option<String>>(8)?.unwrap_or_default(),
            row.get::<_, Option<String>>(9)?.unwrap_or_default(),
            row.get::<_, String>(10)?,
        ))
    })?;
    let mut previous_hash = String::new();
    let mut entries = 0usize;
    for row in rows {
        let (
            id,
            operator_id,
            student_id,
            project_id,
            repository,
            operation,
            outcome,
            detail,
            stored_previous,
            stored_hash,
            created_at,
        ) = row?;
        let expected = audit_hash(
            &previous_hash,
            operator_id.as_deref(),
            student_id.as_deref(),
            project_id.as_deref(),
            repository.as_deref(),
            &operation,
            &outcome,
            &detail,
            &created_at,
        );
        if stored_previous != previous_hash || stored_hash != expected {
            return Ok(AuditVerification {
                valid: false,
                entries,
                broken_at: Some(id),
                reason: Some(if stored_previous != previous_hash {
                    "audit link does not match the preceding entry".to_string()
                } else {
                    "audit entry hash does not match its contents".to_string()
                }),
            });
        }
        previous_hash = stored_hash;
        entries += 1;
    }
    Ok(AuditVerification {
        valid: true,
        entries,
        broken_at: None,
        reason: None,
    })
}

fn list_students_conn(conn: &Connection) -> Result<Vec<BrokerStudent>, BrokerError> {
    let mut stmt = conn.prepare(
        "SELECT student_id, github_account_id, github_login, authorization_status,
                scopes, credential_ref, created_at, updated_at
         FROM broker_students ORDER BY student_id",
    )?;
    let students = stmt
        .query_map([], |row| {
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
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(students)
}

fn consistency_issues(
    students: &[BrokerStudent],
    credentials: &dyn CredentialStore,
) -> Result<Vec<ConsistencyIssue>, BrokerError> {
    let mut issues = Vec::new();
    for student in students {
        match student.credential_ref.as_deref() {
            Some(reference) => {
                let present = credentials
                    .get(BROKER_CREDENTIAL_SERVICE, reference)
                    .map_err(|error| BrokerError::Unavailable(error.to_string()))?
                    .is_some();
                if !present {
                    issues.push(ConsistencyIssue::MissingCredential {
                        student_id: student.student_id.clone(),
                        credential_ref: reference.to_string(),
                        status: student.authorization_status.clone(),
                    });
                }
            }
            None if student.authorization_status == "authorized" => {
                issues.push(ConsistencyIssue::MissingCredentialReference {
                    student_id: student.student_id.clone(),
                });
            }
            None => {}
        }
    }
    Ok(issues)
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
             CREATE TABLE IF NOT EXISTS broker_git_grants (
                operator_id TEXT NOT NULL,
                project_id TEXT NOT NULL,
                student_id TEXT NOT NULL,
                repository TEXT NOT NULL,
                repository_id TEXT NOT NULL,
                owner_account_id TEXT NOT NULL,
                can_write INTEGER NOT NULL,
                student_account_id TEXT NOT NULL,
                PRIMARY KEY (operator_id, project_id, student_id, repository_id)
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
                previous_hash TEXT NOT NULL DEFAULT '',
                entry_hash TEXT NOT NULL DEFAULT '',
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
        self.authenticate_hash(&hash_token(token))
    }

    fn authenticate_hash(&self, token_hash: &str) -> Result<Option<String>, BrokerError> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                "SELECT operator_id FROM broker_operators
                 WHERE token_hash = ?1 AND disabled = 0",
                [token_hash],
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
        drop(conn);
        // Route through the hash-chained audit writer so this security event
        // cannot fall outside the verifiable trail.
        self.audit(
            Some(operator_id),
            Some(student_id),
            None,
            None,
            "reassign_account",
            "ok",
            &format!(
                "{} -> {} ({})",
                existing.github_account_id, new_account_id, reason
            ),
        )?;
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

    /// Deletes the stored credential and revokes the student in one audited
    /// operation. Both the HTTP API and the CLI use this path.
    pub fn revoke_student(
        &self,
        student_id: &str,
        operator_id: &str,
        credentials: &dyn CredentialStore,
    ) -> Result<(), BrokerError> {
        let student = self
            .student(student_id)?
            .ok_or_else(|| BrokerError::NotFound(format!("student {student_id} not registered")))?;
        if let Some(reference) = student.credential_ref.as_deref() {
            credentials
                .delete(BROKER_CREDENTIAL_SERVICE, reference)
                .map_err(|error| BrokerError::Unavailable(error.to_string()))?;
        }
        self.set_status(student_id, "revoked")?;
        self.audit(
            Some(operator_id),
            Some(student_id),
            None,
            None,
            "revoke",
            "ok",
            "authorization revoked",
        )
    }

    pub fn grant_git_access(
        &self,
        grant: &GitGrant<'_>,
        granted_by: &str,
    ) -> Result<(), BrokerError> {
        git_transport::repository_parts(grant.repository)?;
        poc_core::ids::ProjectId::new(grant.project_id)
            .map_err(|error| BrokerError::BadRequest(error.to_string()))?;
        if [grant.repository_id, grant.owner_account_id]
            .iter()
            .any(|id| {
                id.parse::<u64>()
                    .map_or(true, |value| value == 0 || value.to_string() != *id)
            })
        {
            return Err(BrokerError::BadRequest(
                "repository and owner ids must be positive GitHub ids".to_string(),
            ));
        }
        let mut conn = self.conn()?;
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = transaction.execute(
                "INSERT INTO broker_git_grants
                    (operator_id, project_id, student_id, repository, repository_id, owner_account_id, can_write, student_account_id)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, github_account_id
                   FROM broker_students
                 WHERE student_id = ?3
                   AND EXISTS(SELECT 1 FROM broker_operators WHERE operator_id = ?1 AND disabled = 0)
                 ON CONFLICT(operator_id, project_id, student_id, repository_id) DO UPDATE SET
                    repository = excluded.repository,
                    owner_account_id = excluded.owner_account_id,
                    can_write = excluded.can_write,
                    student_account_id = excluded.student_account_id",
                params![grant.operator_id, grant.project_id, grant.student_id, grant.repository,
                    grant.repository_id, grant.owner_account_id, grant.write],
            )?;
        if changed == 0 {
            return Err(BrokerError::NotFound(
                "registered student and enabled operator required".into(),
            ));
        }
        Self::append_audit(
            &transaction,
            Some(granted_by),
            Some(grant.student_id),
            Some(grant.project_id),
            Some(grant.repository),
            "git_grant",
            "ok",
            &format!(
                "operator {} granted {} access",
                grant.operator_id,
                if grant.write { "write" } else { "read" }
            ),
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn has_git_grant(&self, grant: &GitGrant<'_>) -> Result<bool, BrokerError> {
        Ok(self.resolve_git_grant(grant)?.is_some())
    }

    fn resolve_git_grant(&self, grant: &GitGrant<'_>) -> Result<Option<String>, BrokerError> {
        let conn = self.conn()?;
        let mut query = conn.prepare(
            "SELECT repository_id FROM broker_git_grants
             WHERE operator_id = ?1 AND project_id = ?2 AND student_id = ?3
               AND repository = ?4 AND (?5 = '' OR repository_id = ?5)
               AND owner_account_id = ?6 AND (NOT ?7 OR can_write)
               AND student_account_id = (SELECT github_account_id FROM broker_students WHERE student_id = ?3)
             LIMIT 2",
        )?;
        let ids = query
            .query_map(
                params![
                    grant.operator_id,
                    grant.project_id,
                    grant.student_id,
                    grant.repository,
                    grant.repository_id,
                    grant.owner_account_id,
                    grant.write
                ],
                |row| row.get::<_, String>(0),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        match ids.as_slice() {
            [] => Ok(None),
            [id] => Ok(Some(id.clone())),
            _ => Err(BrokerError::Conflict(
                "multiple grants match this repository name".into(),
            )),
        }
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
        let mut conn = self.conn()?;
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::append_audit(
            &transaction,
            operator_id,
            student_id,
            project_id,
            repository,
            operation,
            outcome,
            detail,
        )?;
        transaction.commit()?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn append_audit(
        conn: &Connection,
        operator_id: Option<&str>,
        student_id: Option<&str>,
        project_id: Option<&str>,
        repository: Option<&str>,
        operation: &str,
        outcome: &str,
        detail: &str,
    ) -> Result<(), BrokerError> {
        let detail = poc_core::redaction::redact_secrets(detail);
        let created_at = Utc::now().to_rfc3339();
        let previous_hash: String = conn
            .query_row(
                "SELECT entry_hash FROM broker_audit ORDER BY id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_default();
        let entry_hash = audit_hash(
            &previous_hash,
            operator_id,
            student_id,
            project_id,
            repository,
            operation,
            outcome,
            &detail,
            &created_at,
        );
        conn.execute(
            "INSERT INTO broker_audit
                (operator_id, student_id, project_id, repository, operation, outcome,
                 detail, previous_hash, entry_hash, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                operator_id,
                student_id,
                project_id,
                repository,
                operation,
                outcome,
                detail,
                previous_hash,
                entry_hash,
                created_at
            ],
        )?;
        Ok(())
    }

    pub fn verify_audit_chain(&self) -> Result<AuditVerification, BrokerError> {
        let conn = self.conn()?;
        verify_audit_conn(&conn)
    }

    pub fn list_students(&self) -> Result<Vec<BrokerStudent>, BrokerError> {
        let conn = self.conn()?;
        list_students_conn(&conn)
    }

    /// Compares database authorization state with the credential store. Never
    /// repairs anything: an inconsistent restore must be resolved explicitly.
    pub fn check_credential_consistency(
        &self,
        credentials: &dyn CredentialStore,
    ) -> Result<Vec<ConsistencyIssue>, BrokerError> {
        consistency_issues(&self.list_students()?, credentials)
    }

    /// Verifies a candidate database before it is allowed to replace the live
    /// one. This is strictly read-only: it never modifies the database or the
    /// credential store, and it never prints a secret.
    pub fn restore_preflight(
        path: &FsPath,
        credentials: &dyn CredentialStore,
    ) -> Result<RestoreReport, BrokerError> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let integrity: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        let audit_entries: i64 =
            conn.query_row("SELECT COUNT(*) FROM broker_audit", [], |row| row.get(0))?;
        let verification = verify_audit_conn(&conn)?;
        let mut issues = consistency_issues(&list_students_conn(&conn)?, credentials)?;
        if integrity != "ok" {
            issues.push(ConsistencyIssue::DatabaseIntegrity {
                detail: integrity.clone(),
            });
        }
        if !verification.valid {
            issues.push(ConsistencyIssue::AuditChainInvalid {
                broken_at: verification.broken_at,
                reason: verification.reason.clone(),
            });
        }
        Ok(RestoreReport {
            path: path.display().to_string(),
            integrity,
            audit_entries,
            audit_valid: verification.valid,
            can_restore: issues.is_empty(),
            issues,
        })
    }

    /// Creates a verified copy of the broker database. Credentials are in the
    /// OS store and are deliberately not part of this backup.
    pub fn backup_to(&self, path: &FsPath) -> Result<BrokerBackupReport, BrokerError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        {
            let source = self.conn()?;
            let mut destination = Connection::open(path)?;
            let backup = rusqlite::backup::Backup::new(&source, &mut destination)?;
            backup.run_to_completion(64, StdDuration::from_millis(10), None)?;
        }
        let conn = Connection::open(path)?;
        let integrity: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        let audit_entries: i64 =
            conn.query_row("SELECT COUNT(*) FROM broker_audit", [], |row| row.get(0))?;
        let verification = verify_audit_conn(&conn)?;
        if integrity != "ok" || !verification.valid {
            return Err(BrokerError::Conflict(format!(
                "broker backup failed verification (integrity {integrity}, audit valid {})",
                verification.valid
            )));
        }
        Ok(BrokerBackupReport {
            path: path.display().to_string(),
            integrity,
            audit_entries,
            audit_valid: verification.valid,
        })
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

#[derive(Clone)]
pub struct CredentialLease {
    pub operator_id: String,
    pub student_id: String,
    pub repository: String,
    pub expires_at: DateTime<Utc>,
    pub project_id: String,
    pub repository_id: String,
    pub owner_account_id: String,
    pub operator_token_hash: String,
    pub student_account_id: String,
    pub write: bool,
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

fn operator_bearer(headers: &HeaderMap) -> Result<&str, BrokerError> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .ok_or_else(|| BrokerError::Unauthorized("operator token required".to_string()))
}

fn authenticate(state: &BrokerState, headers: &HeaderMap) -> Result<String, BrokerError> {
    state
        .broker
        .authenticate(operator_bearer(headers)?)?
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
            "/v1/students/:student_id/repositories",
            post(create_student_repository),
        )
        .route("/v2/students/:student_id/git-lease", post(create_git_lease))
        .route(
            "/v2/git/:owner/:repository/*operation",
            get(git_transport::proxy).post(git_transport::proxy),
        )
        .route(
            "/v2/github/repos/:owner/:repo",
            get(git_transport::metadata_root),
        )
        .route(
            "/v2/github/repos/:owner/:repo/*path",
            get(git_transport::metadata_detail),
        )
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
    state
        .broker
        .revoke_student(&student_id, &operator, state.credentials.as_ref())?;
    Ok(Json(json!({ "status": "revoked" })))
}

#[derive(Deserialize)]
struct CreateStudentRepositoryRequest {
    project_id: String,
    github_account_id: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default = "default_private")]
    private: bool,
}

fn default_private() -> bool {
    true
}

async fn create_student_repository(
    State(state): State<Arc<BrokerState>>,
    Path(student_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<CreateStudentRepositoryRequest>,
) -> Result<(StatusCode, Json<Value>), BrokerError> {
    let operator = authenticate(&state, &headers)?;
    if body.name.is_empty()
        || body.name.len() > 100
        || !body
            .name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
        || body.description.len() > 350
    {
        return Err(BrokerError::BadRequest(
            "invalid repository name or description".into(),
        ));
    }
    let student = state
        .broker
        .student(&student_id)?
        .ok_or_else(|| BrokerError::NotFound(format!("student {student_id} not registered")))?;
    if student.authorization_status != "authorized"
        || student.github_account_id != body.github_account_id
    {
        state.broker.audit(
            Some(&operator),
            Some(&student_id),
            Some(&body.project_id),
            None,
            "repository_create",
            "denied",
            "student authorization/account mismatch",
        )?;
        return Err(BrokerError::Forbidden(
            "student authorization does not match the verified account".into(),
        ));
    }
    gate_github(&state, &student_id)?;
    let reference = student
        .credential_ref
        .ok_or_else(|| BrokerError::Conflict("no stored credential".into()))?;
    let token = state
        .credentials
        .get(BROKER_CREDENTIAL_SERVICE, &reference)
        .map_err(|error| BrokerError::Unavailable(error.to_string()))?
        .ok_or_else(|| BrokerError::Conflict("stored credential is missing".into()))?;
    let response = reqwest::Client::new()
        .post("https://api.github.com/user/repos")
        .bearer_auth(token.expose())
        .header("User-Agent", "Rivet-Project-Operations-Cockpit")
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&json!({ "name": body.name, "description": body.description, "private": body.private, "auto_init": true }))
        .send().await.map_err(|error| BrokerError::Unavailable(error.to_string()))?;
    let status = response.status();
    let result: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let outcome = if status.is_client_error() {
            "denied"
        } else {
            "error"
        };
        state.broker.audit(
            Some(&operator),
            Some(&student_id),
            Some(&body.project_id),
            None,
            "repository_create",
            outcome,
            &format!("GitHub API returned {}", status.as_u16()),
        )?;
        return Err(if status.as_u16() == 401 || status.as_u16() == 403 {
            BrokerError::Forbidden("GitHub authorization cannot create repositories; reauthorize with repository creation access".into())
        } else if status.as_u16() == 422 {
            BrokerError::Conflict("GitHub rejected the repository name or it already exists".into())
        } else {
            BrokerError::Unavailable(format!("GitHub API returned {}", status.as_u16()))
        });
    }
    if result["owner"]["id"]
        .as_u64()
        .map(|id| id.to_string())
        .as_deref()
        != Some(body.github_account_id.as_str())
    {
        state.broker.audit(
            Some(&operator),
            Some(&student_id),
            Some(&body.project_id),
            None,
            "repository_create",
            "error",
            "GitHub response owner did not match authorized student",
        )?;
        return Err(BrokerError::Forbidden(
            "GitHub returned a repository for a different account".into(),
        ));
    }
    state.broker.audit(
        Some(&operator),
        Some(&student_id),
        Some(&body.project_id),
        result["full_name"].as_str(),
        "repository_create",
        "ok",
        "private repository created",
    )?;
    Ok((StatusCode::CREATED, Json(result)))
}

#[derive(Deserialize)]
pub struct LeaseRequest {
    #[serde(default)]
    pub write: bool,
    pub project_id: String,
    pub repository: String,
    #[serde(default)]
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
    git_transport::repository_parts(&body.repository)?;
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
    let Some(repository_id) = state.broker.resolve_git_grant(&GitGrant {
        operator_id: &operator,
        student_id: &student_id,
        project_id: &body.project_id,
        repository: &body.repository,
        repository_id: &body.repository_id,
        owner_account_id: &body.owner_account_id,
        write: body.write,
    })?
    else {
        state.broker.audit(
            Some(&operator),
            Some(&student_id),
            Some(&body.project_id),
            Some(&body.repository),
            "git_lease_create",
            "denied",
            "no matching operator, project, repository and operation grant",
        )?;
        return Err(BrokerError::Forbidden(
            "Git access is not granted for this operator and project".to_string(),
        ));
    };
    let reference = student
        .credential_ref
        .ok_or_else(|| BrokerError::Conflict("no stored credential".to_string()))?;
    state
        .credentials
        .get(BROKER_CREDENTIAL_SERVICE, &reference)
        .map_err(|error| BrokerError::Unavailable(error.to_string()))?
        .ok_or_else(|| BrokerError::Conflict("stored credential is missing".to_string()))?;
    let lease_id = format!("lease-{}", uuid::Uuid::new_v4().simple());
    let expires_at = Utc::now() + Duration::minutes(2);
    let mut leases = state
        .leases
        .lock()
        .map_err(|_| BrokerError::Unavailable("lease lock".into()))?;
    leases.retain(|_, lease| lease.expires_at > Utc::now());
    if leases.len() >= 1024 {
        return Err(BrokerError::Unavailable(
            "too many active Git leases".into(),
        ));
    }
    state.broker.audit(
        Some(&operator),
        Some(&student_id),
        Some(&body.project_id),
        Some(&body.repository),
        "git_lease_create",
        "ok",
        if body.write {
            "write lease issued"
        } else {
            "read lease issued"
        },
    )?;
    leases.insert(
        lease_id.clone(),
        CredentialLease {
            operator_id: operator.clone(),
            student_id: student_id.clone(),
            repository: body.repository.clone(),
            expires_at,
            project_id: body.project_id.clone(),
            repository_id,
            owner_account_id: body.owner_account_id,
            operator_token_hash: hash_token(operator_bearer(&headers)?),
            student_account_id: student.github_account_id,
            write: body.write,
        },
    );
    Ok(Json(
        json!({ "lease_id": lease_id, "expires_at": expires_at }),
    ))
}

// --------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State as AxumState;
    use axum::http::HeaderValue;
    use poc_adapters::MemoryCredentialStore;
    use std::collections::VecDeque;

    pub(super) struct MockDevice {
        code: DeviceCode,
        outcomes: Mutex<VecDeque<PollOutcome>>,
    }

    impl MockDevice {
        pub(super) fn new(outcomes: Vec<PollOutcome>) -> Self {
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

    pub(super) fn state(device: MockDevice) -> (Arc<BrokerState>, Arc<MemoryCredentialStore>) {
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
                write: false,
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
            .grant_git_access(
                &GitGrant {
                    operator_id: "operator-a",
                    project_id: "proj-1",
                    student_id: "student-1",
                    repository: "student-1/repo",
                    repository_id: "12345",
                    owner_account_id: "424242",
                    write: false,
                },
                "broker-admin",
            )
            .unwrap();

        // A repository name alone is not enough: the immutable ids must match.
        let wrong_id = create_git_lease(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
            Json(LeaseRequest {
                write: false,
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
                write: false,
                project_id: "proj-1".to_string(),
                repository: "student-1/repo".to_string(),
                repository_id: String::new(),
                owner_account_id: "424242".to_string(),
            }),
        )
        .await
        .unwrap();
        let lease_id = lease.0["lease_id"].as_str().unwrap().to_string();

        assert!(!lease.0.to_string().contains("ghu_token"));
        assert_eq!(
            state.leases.lock().unwrap()[&lease_id].repository_id,
            "12345"
        );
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

    #[test]
    fn audit_hash_chain_detects_tampered_rows_and_refuses_backup() {
        let dir = tempfile::tempdir().unwrap();
        let broker = Broker::open(dir.path().join("broker.sqlite3")).unwrap();
        broker
            .audit(
                Some("operator-a"),
                Some("student-1"),
                Some("proj-1"),
                Some("owner/repo"),
                "test",
                "ok",
                "original detail",
            )
            .unwrap();
        broker
            .audit(None, Some("student-1"), None, None, "test", "ok", "second")
            .unwrap();

        let valid = broker.verify_audit_chain().unwrap();
        assert!(valid.valid);
        assert_eq!(valid.entries, 2);
        assert!(valid.broken_at.is_none());

        {
            let conn = broker.conn().unwrap();
            conn.execute(
                "UPDATE broker_audit SET detail = 'tampered' WHERE id = 1",
                [],
            )
            .unwrap();
        }
        let invalid = broker.verify_audit_chain().unwrap();
        assert!(!invalid.valid);
        assert_eq!(invalid.broken_at, Some(1));
        assert!(invalid
            .reason
            .unwrap()
            .contains("hash does not match its contents"));

        let backup = dir.path().join("backup.sqlite3");
        assert!(matches!(
            broker.backup_to(&backup),
            Err(BrokerError::Conflict(_))
        ));
    }

    #[test]
    fn audit_hash_chain_detects_a_deleted_middle_row() {
        let broker = Broker::open_in_memory().unwrap();
        for detail in ["first", "second", "third"] {
            broker
                .audit(None, None, None, None, "test", "ok", detail)
                .unwrap();
        }
        {
            let conn = broker.conn().unwrap();
            conn.execute("DELETE FROM broker_audit WHERE id = 2", [])
                .unwrap();
        }
        let verification = broker.verify_audit_chain().unwrap();
        assert!(!verification.valid);
        assert_eq!(verification.broken_at, Some(3));
        assert!(verification.reason.unwrap().contains("preceding entry"));
    }

    #[test]
    fn backup_is_verified_and_restore_preflight_requires_the_credential_store() {
        let dir = tempfile::tempdir().unwrap();
        let broker = Broker::open(dir.path().join("broker.sqlite3")).unwrap();
        broker
            .bind_authenticated_account("student-1", "424242", "one")
            .unwrap();
        broker
            .set_authorized("student-1", "repo", "student:student-1:424242")
            .unwrap();
        broker
            .audit(None, Some("student-1"), None, None, "test", "ok", "entry")
            .unwrap();

        let credentials = MemoryCredentialStore::new();
        credentials
            .set(
                BROKER_CREDENTIAL_SERVICE,
                "student:student-1:424242",
                &Secret::new("ghu_student_token"),
            )
            .unwrap();

        let backup = dir.path().join("backups/broker.sqlite3");
        let report = broker.backup_to(&backup).unwrap();
        assert_eq!(report.integrity, "ok");
        assert!(report.audit_valid);
        assert_eq!(report.audit_entries, 1);
        assert!(backup.exists());

        let ready = Broker::restore_preflight(&backup, &credentials).unwrap();
        assert!(ready.can_restore);
        assert!(ready.issues.is_empty());
        assert_eq!(ready.audit_entries, 1);

        // Database restored without the credential store: refused, not silently
        // accepted with an authorization that cannot work.
        let missing = Broker::restore_preflight(&backup, &MemoryCredentialStore::new()).unwrap();
        assert!(!missing.can_restore);
        assert!(matches!(
            missing.issues.first(),
            Some(ConsistencyIssue::MissingCredential { .. })
        ));
        assert!(backup.exists(), "preflight must not modify the candidate");
    }

    #[test]
    fn consistency_check_reports_an_authorized_student_without_a_credential_ref() {
        let broker = Broker::open_in_memory().unwrap();
        broker
            .bind_authenticated_account("student-1", "424242", "one")
            .unwrap();
        broker.set_status("student-1", "authorized").unwrap();
        let issues = broker
            .check_credential_consistency(&MemoryCredentialStore::new())
            .unwrap();
        assert!(matches!(
            issues.first(),
            Some(ConsistencyIssue::MissingCredentialReference { student_id })
                if student_id == "student-1"
        ));
    }

    #[tokio::test]
    async fn revocation_deletes_the_credential_and_blocks_later_leases() {
        let (state, credentials) = state(MockDevice::new(vec![]));
        let headers = auth_headers(&state, "operator-a");
        state
            .broker
            .bind_authenticated_account("student-1", "424242", "one")
            .unwrap();
        state
            .broker
            .set_authorized("student-1", "repo", "student:student-1:424242")
            .unwrap();
        credentials
            .set(
                BROKER_CREDENTIAL_SERVICE,
                "student:student-1:424242",
                &Secret::new("ghu_token"),
            )
            .unwrap();
        state
            .broker
            .grant_git_access(
                &GitGrant {
                    operator_id: "operator-a",
                    project_id: "proj-1",
                    student_id: "student-1",
                    repository: "student-1/repo",
                    repository_id: "12345",
                    owner_account_id: "424242",
                    write: false,
                },
                "broker-admin",
            )
            .unwrap();
        let request = || LeaseRequest {
            write: false,
            project_id: "proj-1".to_string(),
            repository: "student-1/repo".to_string(),
            repository_id: "12345".to_string(),
            owner_account_id: "424242".to_string(),
        };
        assert!(create_git_lease(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
            Json(request()),
        )
        .await
        .is_ok());

        state
            .broker
            .revoke_student("student-1", "operator-a", state.credentials.as_ref())
            .unwrap();
        assert!(credentials
            .get(BROKER_CREDENTIAL_SERVICE, "student:student-1:424242")
            .unwrap()
            .is_none());
        let denied = create_git_lease(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers.clone(),
            Json(request()),
        )
        .await;
        assert!(matches!(denied, Err(BrokerError::Conflict(_))));
        let audit = state.broker.list_audit("student-1", 20).unwrap();
        assert!(audit.iter().any(|entry| entry.operation == "revoke"));

        // Operator revocation disables the token for all later operations.
        state.broker.disable_operator("operator-a").unwrap();
        let unauthorized = create_git_lease(
            AxumState(state.clone()),
            Path("student-1".to_string()),
            headers,
            Json(request()),
        )
        .await;
        assert!(matches!(unauthorized, Err(BrokerError::Unauthorized(_))));
    }
}
