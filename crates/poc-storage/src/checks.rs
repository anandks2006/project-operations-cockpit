use crate::db::{bool_to_int, parse_time, Storage};
use crate::error::Result;
use crate::registry::conv_err;
use chrono::{DateTime, Utc};
use poc_core::ids::ProjectId;
use rusqlite::{params, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    Pass,
    Fail,
    Warning,
    Skipped,
    Unknown,
}

impl CheckResult {
    pub fn as_str(&self) -> &'static str {
        match self {
            CheckResult::Pass => "pass",
            CheckResult::Fail => "fail",
            CheckResult::Warning => "warning",
            CheckResult::Skipped => "skipped",
            CheckResult::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pass" => Some(Self::Pass),
            "fail" => Some(Self::Fail),
            "warning" => Some(Self::Warning),
            "skipped" => Some(Self::Skipped),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }

    pub fn is_problem(&self) -> bool {
        matches!(self, CheckResult::Fail | CheckResult::Warning)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CheckDefinition {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub description: String,
    pub requires_github: bool,
    pub enabled: bool,
    pub config: Value,
    pub version: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRun {
    pub id: String,
    pub check_id: String,
    pub project_id: ProjectId,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub result: CheckResult,
    pub evidence: String,
    pub error: Option<String>,
    pub tool_version: String,
}

const CHECK_DEFINITION_COLUMNS: &str = "id, name, kind, description, requires_github, enabled, config, version, created_at, updated_at";
const CHECK_RUN_COLUMNS: &str =
    "id, check_id, project_id, started_at, finished_at, result, evidence, error, tool_version";

fn row_to_definition(row: &Row<'_>) -> rusqlite::Result<CheckDefinition> {
    let config: String = row.get(6)?;
    Ok(CheckDefinition {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        description: row.get(3)?,
        requires_github: row.get::<_, i64>(4)? != 0,
        enabled: row.get::<_, i64>(5)? != 0,
        config: serde_json::from_str(&config).map_err(conv_err)?,
        version: row.get(7)?,
        created_at: parse_time(&row.get::<_, String>(8)?).map_err(conv_err)?,
        updated_at: parse_time(&row.get::<_, String>(9)?).map_err(conv_err)?,
    })
}

fn row_to_run(row: &Row<'_>) -> rusqlite::Result<CheckRun> {
    let finished: Option<String> = row.get(4)?;
    Ok(CheckRun {
        id: row.get(0)?,
        check_id: row.get(1)?,
        project_id: ProjectId::new(row.get::<_, String>(2)?).map_err(conv_err)?,
        started_at: parse_time(&row.get::<_, String>(3)?).map_err(conv_err)?,
        finished_at: match finished {
            Some(value) => Some(parse_time(&value).map_err(conv_err)?),
            None => None,
        },
        result: crate::registry::parse_enum(row.get(5)?, CheckResult::parse, "check result")?,
        evidence: row.get(6)?,
        error: row.get(7)?,
        tool_version: row.get(8)?,
    })
}

impl Storage {
    /// Inserts check metadata once and keeps its descriptive fields current
    /// without overwriting operator configuration (`enabled`, `config`).
    pub fn ensure_check_definition(&self, definition: &CheckDefinition) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO check_definitions
                (id, name, kind, description, requires_github, enabled, config, version,
                 created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                kind = excluded.kind,
                description = excluded.description,
                requires_github = excluded.requires_github,
                version = excluded.version,
                updated_at = excluded.updated_at",
            params![
                definition.id,
                definition.name,
                definition.kind,
                definition.description,
                bool_to_int(definition.requires_github),
                bool_to_int(definition.enabled),
                serde_json::to_string(&definition.config)?,
                definition.version,
                definition.created_at.to_rfc3339(),
                definition.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn list_check_definitions(&self) -> Result<Vec<CheckDefinition>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHECK_DEFINITION_COLUMNS} FROM check_definitions ORDER BY kind, name"
        ))?;
        let definitions = stmt
            .query_map([], row_to_definition)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(definitions)
    }

    pub fn set_check_enabled(&self, check_id: &str, enabled: bool) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "UPDATE check_definitions SET enabled = ?2, updated_at = ?3 WHERE id = ?1",
            params![check_id, bool_to_int(enabled), Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn record_check_run(&self, run: &CheckRun) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO check_runs
                (id, check_id, project_id, started_at, finished_at, result, evidence,
                 error, tool_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                run.id,
                run.check_id,
                run.project_id.as_str(),
                run.started_at.to_rfc3339(),
                run.finished_at.map(|t| t.to_rfc3339()),
                run.result.as_str(),
                run.evidence,
                run.error,
                run.tool_version,
            ],
        )?;
        Ok(())
    }

    pub fn list_check_runs(&self, project_id: &ProjectId, limit: usize) -> Result<Vec<CheckRun>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHECK_RUN_COLUMNS} FROM check_runs
             WHERE project_id = ?1 ORDER BY started_at DESC LIMIT ?2"
        ))?;
        let runs = stmt
            .query_map(params![project_id.as_str(), limit as i64], row_to_run)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(runs)
    }

    /// The most recent run of every check for one project.
    pub fn latest_check_runs(&self, project_id: &ProjectId) -> Result<Vec<CheckRun>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHECK_RUN_COLUMNS} FROM check_runs r
             WHERE r.project_id = ?1
               AND r.started_at = (
                   SELECT MAX(inner_run.started_at) FROM check_runs inner_run
                   WHERE inner_run.project_id = r.project_id AND inner_run.check_id = r.check_id
               )
             ORDER BY r.check_id"
        ))?;
        let runs = stmt
            .query_map([project_id.as_str()], row_to_run)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(runs)
    }

    /// The most recent run of every check for every project.
    pub fn latest_check_runs_all(&self) -> Result<Vec<CheckRun>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {CHECK_RUN_COLUMNS} FROM check_runs r
             WHERE r.started_at = (
                 SELECT MAX(inner_run.started_at) FROM check_runs inner_run
                 WHERE inner_run.project_id = r.project_id AND inner_run.check_id = r.check_id
             )
             ORDER BY r.project_id, r.check_id"
        ))?;
        let runs = stmt
            .query_map([], row_to_run)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(runs)
    }

    pub fn check_run_count(&self) -> Result<i64> {
        let conn = self.conn()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM check_runs", [], |row| row.get(0))?)
    }
}
