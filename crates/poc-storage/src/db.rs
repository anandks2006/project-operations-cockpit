use crate::error::{corrupt, Result, StorageError};
use crate::migrations::MIGRATIONS;
use chrono::Utc;
use rusqlite::{types::ValueRef, Connection};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

/// Tables included in full JSON exports, in dependency-safe order.
pub(crate) const EXPORT_TABLES: &[&str] = &[
    "students",
    "projects",
    "project_students",
    "repositories",
    "milestones",
    "requirements",
    "requirement_links",
    "requirement_history",
    "verification_records",
    "prd_versions",
    "action_items",
    "handoff_notes",
    "activity_events",
    "workspaces",
    "github_identities",
    "check_definitions",
    "check_runs",
    "github_jobs",
    "app_settings",
    "event_outbox",
    "event_inbox",
    "entity_versions",
    "sync_conflicts",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub from_version: u32,
    pub to_version: u32,
    pub applied: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupReport {
    pub path: String,
    pub schema_version: u32,
    pub integrity: String,
    pub verified: bool,
}

/// Owns a local SQLite connection. A single connection behind a mutex is
/// sufficient for a two-operator desktop application and keeps transaction
/// usage simple and auditable.
pub struct Storage {
    conn: Mutex<Connection>,
    location: String,
}

impl Storage {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)?;
        Self::configure(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            location: path.display().to_string(),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::configure(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            location: "<memory>".to_string(),
        })
    }

    fn configure(conn: &Connection) -> Result<()> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // WAL is unavailable for in-memory databases; ignore that case.
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Ok(())
    }

    pub(crate) fn conn(&self) -> Result<MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| StorageError::LockPoisoned)
    }

    pub fn location(&self) -> &str {
        &self.location
    }

    /// Applies every pending migration inside a transaction and records it.
    pub fn migrate(&self) -> Result<MigrationReport> {
        let mut conn = self.conn()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                description TEXT NOT NULL,
                applied_at TEXT NOT NULL
            );",
        )?;
        let current: u32 = conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;
        let mut applied = Vec::new();
        for migration in MIGRATIONS.iter().filter(|m| m.version > current) {
            let tx = conn.transaction()?;
            tx.execute_batch(migration.sql)
                .map_err(|e| StorageError::Migration {
                    version: migration.version,
                    message: e.to_string(),
                })?;
            tx.execute(
                "INSERT INTO schema_migrations (version, description, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![
                    migration.version,
                    migration.description,
                    Utc::now().to_rfc3339()
                ],
            )?;
            tx.commit()?;
            applied.push(migration.version);
        }
        let to_version: u32 = conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;
        Ok(MigrationReport {
            from_version: current,
            to_version,
            applied,
        })
    }

    pub fn schema_version(&self) -> Result<u32> {
        let conn = self.conn()?;
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_migrations')",
            [],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(0);
        }
        Ok(conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn integrity_check(&self) -> Result<String> {
        let conn = self.conn()?;
        let result: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        Ok(result)
    }

    /// Creates a consistent SQLite backup using the online backup API.
    pub fn backup_to(&self, path: impl AsRef<Path>) -> Result<BackupReport> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        {
            // Scoped so the connection lock is released before verification.
            let source = self.conn()?;
            let mut destination = Connection::open(path)?;
            let backup = rusqlite::backup::Backup::new(&source, &mut destination)?;
            backup.run_to_completion(64, std::time::Duration::from_millis(10), None)?;
        }
        self.verify_backup(path)
    }

    /// A backup is not trusted until it has been opened, integrity-checked,
    /// and confirmed to carry the expected schema version.
    pub fn verify_backup(&self, path: impl AsRef<Path>) -> Result<BackupReport> {
        let path = path.as_ref();
        let conn = Connection::open(path)?;
        let integrity: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        let schema_version: u32 = conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;
        let expected = self.schema_version()?;
        let verified = integrity == "ok" && schema_version == expected;
        if !verified {
            return Err(StorageError::BackupVerification(format!(
                "integrity={integrity}, schema={schema_version}, expected={expected}"
            )));
        }
        Ok(BackupReport {
            path: path.display().to_string(),
            schema_version,
            integrity,
            verified,
        })
    }

    /// Restores a verified backup into a separate test location and checks it.
    pub fn restore_to(
        &self,
        backup: impl AsRef<Path>,
        target: impl AsRef<Path>,
    ) -> Result<BackupReport> {
        let backup = backup.as_ref();
        let target = target.as_ref();
        let verified = self.verify_backup(backup)?;
        if let Some(parent) = target.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::copy(backup, target)?;
        let restored = Connection::open(target)?;
        let integrity: String =
            restored.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        if integrity != "ok" {
            return Err(StorageError::BackupVerification(format!(
                "restored copy failed integrity check: {integrity}"
            )));
        }
        Ok(BackupReport {
            path: target.display().to_string(),
            schema_version: verified.schema_version,
            integrity,
            verified: true,
        })
    }

    /// Full operational dataset as documented JSON.
    pub fn export_json(&self) -> Result<Value> {
        let conn = self.conn()?;
        let mut export = Map::new();
        export.insert(
            "exported_at".to_string(),
            Value::String(Utc::now().to_rfc3339()),
        );
        export.insert(
            "schema_version".to_string(),
            json!(self.schema_version_inner(&conn)?),
        );
        export.insert("format".to_string(), json!("poc-export-v1"));
        let mut tables = Map::new();
        for table in EXPORT_TABLES {
            let mut stmt = conn.prepare(&format!("SELECT * FROM {table}"))?;
            let column_names: Vec<String> = stmt
                .column_names()
                .iter()
                .map(|name| name.to_string())
                .collect();
            let mut rows = stmt.query([])?;
            let mut records = Vec::new();
            while let Some(row) = rows.next()? {
                let mut record = Map::new();
                for (index, name) in column_names.iter().enumerate() {
                    let value = row.get_ref(index)?;
                    record.insert(name.clone(), sql_value_to_json(value));
                }
                records.push(Value::Object(record));
            }
            tables.insert(table.to_string(), Value::Array(records));
        }
        export.insert("tables".to_string(), Value::Object(tables));
        Ok(Value::Object(export))
    }

    pub fn export_json_to(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let export = self.export_json()?;
        std::fs::write(path, serde_json::to_vec_pretty(&export)?)?;
        Ok(())
    }

    fn schema_version_inner(&self, conn: &Connection) -> Result<u32> {
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_migrations')",
            [],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(0);
        }
        Ok(conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn table_count(&self, table: &str) -> Result<i64> {
        // Only known internal tables may be counted; table is never user input.
        if !EXPORT_TABLES.contains(&table) && table != "event_pending" {
            return Err(corrupt("table_count", format!("unknown table {table}")));
        }
        let conn = self.conn()?;
        Ok(
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })?,
        )
    }
}

fn sql_value_to_json(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).to_string()),
        ValueRef::Blob(b) => Value::String(format!("<blob {} bytes>", b.len())),
    }
}

/// Parses an RFC 3339 timestamp stored in SQLite.
pub(crate) fn parse_time(value: &str) -> Result<chrono::DateTime<Utc>> {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| corrupt("timestamp", format!("{value}: {e}")))
}

pub(crate) fn bool_to_int(value: bool) -> i64 {
    if value {
        1
    } else {
        0
    }
}
