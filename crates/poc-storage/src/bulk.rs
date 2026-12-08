use crate::db::{parse_time, Storage};
use crate::error::{Result, StorageError};
use chrono::{DateTime, Utc};
use poc_core::ids::ProjectId;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BulkRunStatus {
    Pending,
    Running,
    Completed,
    Cancelled,
    Failed,
}

impl BulkRunStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            BulkRunStatus::Pending => "pending",
            BulkRunStatus::Running => "running",
            BulkRunStatus::Completed => "completed",
            BulkRunStatus::Cancelled => "cancelled",
            BulkRunStatus::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "running" => Some(Self::Running),
            "completed" => Some(Self::Completed),
            "cancelled" => Some(Self::Cancelled),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BulkItemStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Skipped,
}

impl BulkItemStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            BulkItemStatus::Pending => "pending",
            BulkItemStatus::Running => "running",
            BulkItemStatus::Succeeded => "succeeded",
            BulkItemStatus::Failed => "failed",
            BulkItemStatus::Cancelled => "cancelled",
            BulkItemStatus::Skipped => "skipped",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "running" => Some(Self::Running),
            "succeeded" => Some(Self::Succeeded),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            "skipped" => Some(Self::Skipped),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkRun {
    pub id: String,
    pub kind: String,
    pub status: BulkRunStatus,
    pub dry_run: bool,
    pub requested_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BulkItem {
    pub id: String,
    pub run_id: String,
    pub project_id: ProjectId,
    pub status: BulkItemStatus,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub attempts: u32,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkProgress {
    pub pending: i64,
    pub running: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub cancelled: i64,
    pub skipped: i64,
}

impl BulkProgress {
    pub fn total(&self) -> i64 {
        self.pending + self.running + self.succeeded + self.failed + self.cancelled + self.skipped
    }

    pub fn finished(&self) -> i64 {
        self.succeeded + self.failed + self.cancelled + self.skipped
    }
}

const RUN_COLUMNS: &str = "id, kind, status, dry_run, requested_by, created_at, updated_at";
const ITEM_COLUMNS: &str = "id, run_id, project_id, status, result, error, attempts, updated_at";

fn row_to_run(row: &Row<'_>) -> rusqlite::Result<BulkRun> {
    Ok(BulkRun {
        id: row.get(0)?,
        kind: row.get(1)?,
        status: crate::registry::parse_enum(row.get(2)?, BulkRunStatus::parse, "bulk run status")?,
        dry_run: row.get::<_, i64>(3)? != 0,
        requested_by: row.get(4)?,
        created_at: parse_time(&row.get::<_, String>(5)?).map_err(crate::registry::conv_err)?,
        updated_at: parse_time(&row.get::<_, String>(6)?).map_err(crate::registry::conv_err)?,
    })
}

fn row_to_item(row: &Row<'_>) -> rusqlite::Result<BulkItem> {
    let result: Option<String> = row.get(4)?;
    Ok(BulkItem {
        id: row.get(0)?,
        run_id: row.get(1)?,
        project_id: ProjectId::new(row.get::<_, String>(2)?).map_err(crate::registry::conv_err)?,
        status: crate::registry::parse_enum(
            row.get(3)?,
            BulkItemStatus::parse,
            "bulk item status",
        )?,
        result: match result {
            Some(value) => Some(serde_json::from_str(&value).map_err(crate::registry::conv_err)?),
            None => None,
        },
        error: row.get(5)?,
        attempts: row.get(6)?,
        updated_at: parse_time(&row.get::<_, String>(7)?).map_err(crate::registry::conv_err)?,
    })
}

impl Storage {
    /// Creates a run with one pending item per project, in one transaction.
    pub fn create_bulk_run(
        &self,
        kind: &str,
        project_ids: &[ProjectId],
        requested_by: &str,
    ) -> Result<(BulkRun, Vec<BulkItem>)> {
        if project_ids.is_empty() {
            return Err(StorageError::InvalidState(
                "a bulk run needs at least one project".to_string(),
            ));
        }
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let now = Utc::now();
        let run = BulkRun {
            id: format!("run-{}", uuid::Uuid::new_v4().simple()),
            kind: kind.to_string(),
            status: BulkRunStatus::Pending,
            dry_run: false,
            requested_by: requested_by.to_string(),
            created_at: now,
            updated_at: now,
        };
        tx.execute(
            "INSERT INTO bulk_runs (id, kind, status, dry_run, requested_by, created_at, updated_at)
             VALUES (?1, ?2, ?3, 0, ?4, ?5, ?5)",
            params![
                run.id,
                run.kind,
                run.status.as_str(),
                run.requested_by,
                now.to_rfc3339()
            ],
        )?;
        let mut items = Vec::new();
        for project_id in project_ids {
            let item = BulkItem {
                id: format!("item-{}", uuid::Uuid::new_v4().simple()),
                run_id: run.id.clone(),
                project_id: project_id.clone(),
                status: BulkItemStatus::Pending,
                result: None,
                error: None,
                attempts: 0,
                updated_at: now,
            };
            tx.execute(
                "INSERT INTO bulk_items
                    (id, run_id, project_id, status, result, error, attempts, updated_at)
                 VALUES (?1, ?2, ?3, ?4, NULL, NULL, 0, ?5)",
                params![
                    item.id,
                    item.run_id,
                    item.project_id.as_str(),
                    item.status.as_str(),
                    now.to_rfc3339()
                ],
            )?;
            items.push(item);
        }
        tx.commit()?;
        Ok((run, items))
    }

    pub fn get_bulk_run(&self, id: &str) -> Result<Option<BulkRun>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!("SELECT {RUN_COLUMNS} FROM bulk_runs WHERE id = ?1"),
                [id],
                row_to_run,
            )
            .optional()?)
    }

    pub fn list_bulk_runs(&self, limit: usize) -> Result<Vec<BulkRun>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM bulk_runs ORDER BY created_at DESC LIMIT ?1"
        ))?;
        let runs = stmt
            .query_map([limit as i64], row_to_run)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(runs)
    }

    pub fn list_bulk_items(&self, run_id: &str) -> Result<Vec<BulkItem>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {ITEM_COLUMNS} FROM bulk_items WHERE run_id = ?1 ORDER BY updated_at, id"
        ))?;
        let items = stmt
            .query_map([run_id], row_to_item)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(items)
    }

    pub fn bulk_progress(&self, run_id: &str) -> Result<BulkProgress> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT status, COUNT(*) FROM bulk_items WHERE run_id = ?1 GROUP BY status")?;
        let rows = stmt
            .query_map([run_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut progress = BulkProgress::default();
        for (status, count) in rows {
            match BulkItemStatus::parse(&status) {
                Some(BulkItemStatus::Pending) => progress.pending = count,
                Some(BulkItemStatus::Running) => progress.running = count,
                Some(BulkItemStatus::Succeeded) => progress.succeeded = count,
                Some(BulkItemStatus::Failed) => progress.failed = count,
                Some(BulkItemStatus::Cancelled) => progress.cancelled = count,
                Some(BulkItemStatus::Skipped) => progress.skipped = count,
                None => {}
            }
        }
        Ok(progress)
    }

    /// Starts a pending run. Returns false when it is not pending.
    pub fn start_bulk_run(&self, id: &str) -> Result<bool> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "UPDATE bulk_runs SET status = 'running', updated_at = ?2
             WHERE id = ?1 AND status = 'pending'",
            params![id, Utc::now().to_rfc3339()],
        )?;
        Ok(changed > 0)
    }

    /// Atomically claims the next pending item of a run.
    pub fn claim_next_bulk_item(&self, run_id: &str) -> Result<Option<BulkItem>> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let id: Option<String> = tx
            .query_row(
                "SELECT id FROM bulk_items
                 WHERE run_id = ?1 AND status = 'pending'
                 ORDER BY rowid LIMIT 1",
                [run_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = id else {
            tx.commit()?;
            return Ok(None);
        };
        tx.execute(
            "UPDATE bulk_items
             SET status = 'running', attempts = attempts + 1, updated_at = ?2
             WHERE id = ?1",
            params![id, Utc::now().to_rfc3339()],
        )?;
        let item = tx.query_row(
            &format!("SELECT {ITEM_COLUMNS} FROM bulk_items WHERE id = ?1"),
            [&id],
            row_to_item,
        )?;
        tx.commit()?;
        Ok(Some(item))
    }

    pub fn finish_bulk_item(
        &self,
        item_id: &str,
        status: BulkItemStatus,
        result: Option<&serde_json::Value>,
        error: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "UPDATE bulk_items
             SET status = ?2, result = ?3, error = ?4, updated_at = ?5
             WHERE id = ?1",
            params![
                item_id,
                status.as_str(),
                result.map(|value| value.to_string()),
                error,
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(())
    }

    /// Marks a run completed/failed once no item is pending or running.
    pub fn finalize_bulk_run(&self, run_id: &str) -> Result<Option<BulkRunStatus>> {
        let progress = self.bulk_progress(run_id)?;
        if progress.pending > 0 || progress.running > 0 {
            return Ok(None);
        }
        let run = self
            .get_bulk_run(run_id)?
            .ok_or_else(|| StorageError::NotFound {
                entity: "bulk run",
                id: run_id.to_string(),
            })?;
        if matches!(
            run.status,
            BulkRunStatus::Cancelled | BulkRunStatus::Completed | BulkRunStatus::Failed
        ) {
            return Ok(Some(run.status));
        }
        let status = if progress.failed > 0 {
            BulkRunStatus::Failed
        } else {
            BulkRunStatus::Completed
        };
        let conn = self.conn()?;
        conn.execute(
            "UPDATE bulk_runs SET status = ?2, updated_at = ?3 WHERE id = ?1",
            params![run_id, status.as_str(), Utc::now().to_rfc3339()],
        )?;
        Ok(Some(status))
    }

    /// Cancels pending items. A running item is allowed to finish.
    pub fn cancel_bulk_run(&self, run_id: &str) -> Result<()> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE bulk_items SET status = 'cancelled', updated_at = ?2
             WHERE run_id = ?1 AND status = 'pending'",
            params![run_id, Utc::now().to_rfc3339()],
        )?;
        tx.execute(
            "UPDATE bulk_runs SET status = 'cancelled', updated_at = ?2 WHERE id = ?1",
            params![run_id, Utc::now().to_rfc3339()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Requeues only failed items; successful work is never repeated.
    pub fn retry_failed_bulk_items(&self, run_id: &str) -> Result<usize> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let retried = tx.execute(
            "UPDATE bulk_items SET status = 'pending', error = NULL, updated_at = ?2
             WHERE run_id = ?1 AND status IN ('failed', 'cancelled')",
            params![run_id, Utc::now().to_rfc3339()],
        )?;
        if retried > 0 {
            tx.execute(
                "UPDATE bulk_runs SET status = 'pending', updated_at = ?2 WHERE id = ?1",
                params![run_id, Utc::now().to_rfc3339()],
            )?;
        }
        tx.commit()?;
        Ok(retried)
    }

    /// Pending runs left by a restart.
    pub fn recover_bulk_runs(&self) -> Result<usize> {
        let conn = self.conn()?;
        let running = conn.execute(
            "UPDATE bulk_runs SET status = 'pending', updated_at = ?1 WHERE status = 'running'",
            [Utc::now().to_rfc3339()],
        )?;
        conn.execute(
            "UPDATE bulk_items SET status = 'pending', updated_at = ?1 WHERE status = 'running'",
            [Utc::now().to_rfc3339()],
        )?;
        Ok(running)
    }
}
