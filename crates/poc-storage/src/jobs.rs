use crate::db::{parse_time, Storage};
use crate::error::{Result, StorageError};
use chrono::{DateTime, Utc};
use poc_core::ids::ProjectId;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GithubJobStatus {
    Pending,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl GithubJobStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            GithubJobStatus::Pending => "pending",
            GithubJobStatus::Running => "running",
            GithubJobStatus::Done => "done",
            GithubJobStatus::Failed => "failed",
            GithubJobStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "running" => Some(Self::Running),
            "done" => Some(Self::Done),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// A durable unit of GitHub work. Jobs survive restarts and are retried with a
/// `run_after` delay, which is how rate limits are respected without losing
/// requests.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GithubJob {
    pub id: String,
    pub kind: String,
    pub project_id: Option<ProjectId>,
    pub payload: Value,
    pub status: GithubJobStatus,
    pub priority: i64,
    pub attempts: u32,
    pub max_attempts: u32,
    pub last_error: Option<String>,
    pub run_after: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const JOB_COLUMNS: &str = "id, kind, project_id, payload, status, priority, attempts, max_attempts, last_error, run_after, created_at, updated_at";

fn row_to_job(row: &Row<'_>) -> rusqlite::Result<GithubJob> {
    let project: Option<String> = row.get(2)?;
    let payload: String = row.get(3)?;
    Ok(GithubJob {
        id: row.get(0)?,
        kind: row.get(1)?,
        project_id: match project {
            Some(id) => Some(ProjectId::new(id).map_err(crate::registry::conv_err)?),
            None => None,
        },
        payload: serde_json::from_str(&payload).map_err(crate::registry::conv_err)?,
        status: crate::registry::parse_enum(row.get(4)?, GithubJobStatus::parse, "job status")?,
        priority: row.get(5)?,
        attempts: row.get(6)?,
        max_attempts: row.get(7)?,
        last_error: row.get(8)?,
        run_after: parse_time(&row.get::<_, String>(9)?).map_err(crate::registry::conv_err)?,
        created_at: parse_time(&row.get::<_, String>(10)?).map_err(crate::registry::conv_err)?,
        updated_at: parse_time(&row.get::<_, String>(11)?).map_err(crate::registry::conv_err)?,
    })
}

impl Storage {
    pub fn enqueue_github_job(
        &self,
        kind: &str,
        project_id: Option<&ProjectId>,
        payload: Value,
        priority: i64,
    ) -> Result<GithubJob> {
        let conn = self.conn()?;
        let now = Utc::now();
        let job = GithubJob {
            id: format!("job-{}", uuid::Uuid::new_v4().simple()),
            kind: kind.to_string(),
            project_id: project_id.cloned(),
            payload,
            status: GithubJobStatus::Pending,
            priority,
            attempts: 0,
            max_attempts: 3,
            last_error: None,
            run_after: now,
            created_at: now,
            updated_at: now,
        };
        conn.execute(
            "INSERT INTO github_jobs
                (id, kind, project_id, payload, status, priority, attempts, max_attempts,
                 last_error, run_after, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                job.id,
                job.kind,
                job.project_id.as_ref().map(|id| id.as_str()),
                serde_json::to_string(&job.payload)?,
                job.status.as_str(),
                job.priority,
                job.attempts,
                job.max_attempts,
                job.last_error,
                job.run_after.to_rfc3339(),
                job.created_at.to_rfc3339(),
                job.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(job)
    }

    pub fn get_github_job(&self, id: &str) -> Result<Option<GithubJob>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!("SELECT {JOB_COLUMNS} FROM github_jobs WHERE id = ?1"),
                [id],
                row_to_job,
            )
            .optional()?)
    }

    /// Atomically marks the highest-priority ready job as running.
    pub fn claim_next_github_job(&self, now: DateTime<Utc>) -> Result<Option<GithubJob>> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let id: Option<String> = tx
            .query_row(
                "SELECT id FROM github_jobs
                 WHERE status = 'pending' AND run_after <= ?1
                 ORDER BY priority, created_at LIMIT 1",
                [now.to_rfc3339()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = id else {
            tx.commit()?;
            return Ok(None);
        };
        tx.execute(
            "UPDATE github_jobs
             SET status = 'running', attempts = attempts + 1, updated_at = ?2
             WHERE id = ?1",
            params![id, Utc::now().to_rfc3339()],
        )?;
        let job = tx.query_row(
            &format!("SELECT {JOB_COLUMNS} FROM github_jobs WHERE id = ?1"),
            [&id],
            row_to_job,
        )?;
        tx.commit()?;
        Ok(Some(job))
    }

    pub fn complete_github_job(&self, id: &str) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "UPDATE github_jobs SET status = 'done', last_error = NULL, updated_at = ?2
             WHERE id = ?1",
            params![id, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    /// Returns a failed job to pending with a delay, or marks it failed when
    /// attempts are exhausted or the failure is permanent.
    pub fn retry_github_job(
        &self,
        id: &str,
        error: &str,
        run_after: DateTime<Utc>,
        permanent: bool,
    ) -> Result<GithubJobStatus> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let (attempts, max_attempts): (u32, u32) = tx
            .query_row(
                "SELECT attempts, max_attempts FROM github_jobs WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| StorageError::NotFound {
                entity: "github job",
                id: id.to_string(),
            })?;
        let status = if permanent || attempts >= max_attempts {
            GithubJobStatus::Failed
        } else {
            GithubJobStatus::Pending
        };
        tx.execute(
            "UPDATE github_jobs
             SET status = ?2, last_error = ?3, run_after = ?4, updated_at = ?5
             WHERE id = ?1",
            params![
                id,
                status.as_str(),
                error,
                run_after.to_rfc3339(),
                Utc::now().to_rfc3339()
            ],
        )?;
        tx.commit()?;
        Ok(status)
    }

    pub fn cancel_github_job(&self, id: &str) -> Result<bool> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "UPDATE github_jobs SET status = 'cancelled', updated_at = ?2
             WHERE id = ?1 AND status IN ('pending', 'running')",
            params![id, Utc::now().to_rfc3339()],
        )?;
        Ok(changed > 0)
    }

    pub fn list_github_jobs(
        &self,
        status: Option<GithubJobStatus>,
        limit: usize,
    ) -> Result<Vec<GithubJob>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {JOB_COLUMNS} FROM github_jobs
             WHERE (?1 IS NULL OR status = ?1)
             ORDER BY created_at DESC LIMIT ?2"
        ))?;
        let jobs = stmt
            .query_map(
                params![status.map(|status| status.as_str()), limit as i64],
                row_to_job,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(jobs)
    }

    /// Returns jobs left `running` by a crash to the pending state.
    pub fn recover_running_github_jobs(&self) -> Result<usize> {
        let conn = self.conn()?;
        Ok(conn.execute(
            "UPDATE github_jobs SET status = 'pending', updated_at = ?1 WHERE status = 'running'",
            [Utc::now().to_rfc3339()],
        )?)
    }
}
