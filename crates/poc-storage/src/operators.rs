use crate::db::{parse_time, Storage};
use crate::error::{Result, StorageError};
use chrono::{DateTime, Utc};
use rusqlite::{params, OptionalExtension};

/// An operator's application account. The password hash is Argon2-encoded and
/// never leaves the local database or the backup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperatorAccount {
    pub operator_id: String,
    pub display_name: String,
    pub password_hash: Option<String>,
    pub updated_at: DateTime<Utc>,
}

impl OperatorAccount {
    pub fn password_set(&self) -> bool {
        self.password_hash.is_some()
    }
}

/// An authenticated session. Only the SHA-256 hash of the browser token is
/// stored, so a database leak does not leak usable session tokens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub token_hash: String,
    pub operator_id: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

impl Storage {
    pub fn get_operator_account(&self, operator_id: &str) -> Result<Option<OperatorAccount>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                "SELECT operator_id, display_name, password_hash, updated_at
                 FROM operator_accounts WHERE operator_id = ?1",
                [operator_id],
                |row| {
                    Ok(OperatorAccount {
                        operator_id: row.get(0)?,
                        display_name: row.get(1)?,
                        password_hash: row.get(2)?,
                        updated_at: parse_time(&row.get::<_, String>(3)?)
                            .map_err(crate::registry::conv_err)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn list_operator_accounts(&self) -> Result<Vec<OperatorAccount>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT operator_id, display_name, password_hash, updated_at
             FROM operator_accounts ORDER BY operator_id",
        )?;
        let accounts = stmt
            .query_map([], |row| {
                Ok(OperatorAccount {
                    operator_id: row.get(0)?,
                    display_name: row.get(1)?,
                    password_hash: row.get(2)?,
                    updated_at: parse_time(&row.get::<_, String>(3)?)
                        .map_err(crate::registry::conv_err)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(accounts)
    }

    pub fn set_operator_password(&self, operator_id: &str, password_hash: &str) -> Result<()> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "UPDATE operator_accounts SET password_hash = ?2, updated_at = ?3
             WHERE operator_id = ?1",
            params![operator_id, password_hash, Utc::now().to_rfc3339()],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound {
                entity: "operator account",
                id: operator_id.to_string(),
            });
        }
        Ok(())
    }

    pub fn set_operator_display_name(&self, operator_id: &str, display_name: &str) -> Result<()> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "UPDATE operator_accounts SET display_name = ?2, updated_at = ?3
             WHERE operator_id = ?1",
            params![operator_id, display_name, Utc::now().to_rfc3339()],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound {
                entity: "operator account",
                id: operator_id.to_string(),
            });
        }
        Ok(())
    }

    pub fn create_session(
        &self,
        token_hash: &str,
        operator_id: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<()> {
        let conn = self.conn()?;
        let now = Utc::now();
        conn.execute(
            "INSERT INTO sessions (token_hash, operator_id, created_at, expires_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?3)",
            params![
                token_hash,
                operator_id,
                now.to_rfc3339(),
                expires_at.to_rfc3339()
            ],
        )?;
        Ok(())
    }

    pub fn find_session(&self, token_hash: &str) -> Result<Option<Session>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                "SELECT token_hash, operator_id, created_at, expires_at, last_seen_at
                 FROM sessions WHERE token_hash = ?1",
                [token_hash],
                |row| {
                    Ok(Session {
                        token_hash: row.get(0)?,
                        operator_id: row.get(1)?,
                        created_at: parse_time(&row.get::<_, String>(2)?)
                            .map_err(crate::registry::conv_err)?,
                        expires_at: parse_time(&row.get::<_, String>(3)?)
                            .map_err(crate::registry::conv_err)?,
                        last_seen_at: parse_time(&row.get::<_, String>(4)?)
                            .map_err(crate::registry::conv_err)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn delete_session(&self, token_hash: &str) -> Result<()> {
        let conn = self.conn()?;
        conn.execute("DELETE FROM sessions WHERE token_hash = ?1", [token_hash])?;
        Ok(())
    }

    pub fn delete_sessions_for_operator(&self, operator_id: &str) -> Result<usize> {
        let conn = self.conn()?;
        Ok(conn.execute("DELETE FROM sessions WHERE operator_id = ?1", [operator_id])?)
    }

    pub fn delete_expired_sessions(&self, now: DateTime<Utc>) -> Result<usize> {
        let conn = self.conn()?;
        Ok(conn.execute(
            "DELETE FROM sessions WHERE expires_at <= ?1",
            [now.to_rfc3339()],
        )?)
    }

    pub fn session_count(&self) -> Result<i64> {
        let conn = self.conn()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))?)
    }
}
