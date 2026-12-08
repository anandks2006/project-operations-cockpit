use crate::db::Storage;
use crate::error::Result;
use chrono::{DateTime, Utc};
use poc_core::ids::ProjectId;
use poc_core::permissions::ProjectRole;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAccessEntry {
    pub project_id: ProjectId,
    pub operator_id: String,
    pub role: ProjectRole,
    pub granted_at: DateTime<Utc>,
    pub granted_by: String,
}

impl Storage {
    pub fn list_project_access(&self, project_id: &ProjectId) -> Result<Vec<ProjectAccessEntry>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT project_id, operator_id, role, granted_at, granted_by
             FROM project_access WHERE project_id = ?1 ORDER BY operator_id",
        )?;
        let entries = stmt
            .query_map([project_id.as_str()], |row| {
                Ok(ProjectAccessEntry {
                    project_id: ProjectId::new(row.get::<_, String>(0)?)
                        .map_err(crate::registry::conv_err)?,
                    operator_id: row.get(1)?,
                    role: crate::registry::parse_enum(
                        row.get(2)?,
                        ProjectRole::parse,
                        "project role",
                    )?,
                    granted_at: crate::db::parse_time(&row.get::<_, String>(3)?)
                        .map_err(crate::registry::conv_err)?,
                    granted_by: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(entries)
    }

    pub fn set_project_access(
        &self,
        project_id: &ProjectId,
        operator_id: &str,
        role: ProjectRole,
        granted_by: &str,
    ) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO project_access (project_id, operator_id, role, granted_at, granted_by)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(project_id, operator_id) DO UPDATE SET
                role = excluded.role, granted_at = excluded.granted_at,
                granted_by = excluded.granted_by",
            params![
                project_id.as_str(),
                operator_id,
                role.as_str(),
                Utc::now().to_rfc3339(),
                granted_by
            ],
        )?;
        Ok(())
    }

    pub fn remove_project_access(&self, project_id: &ProjectId, operator_id: &str) -> Result<bool> {
        let conn = self.conn()?;
        let removed = conn.execute(
            "DELETE FROM project_access WHERE project_id = ?1 AND operator_id = ?2",
            params![project_id.as_str(), operator_id],
        )?;
        Ok(removed > 0)
    }

    pub fn project_owner_count(&self, project_id: &ProjectId) -> Result<i64> {
        let conn = self.conn()?;
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM project_access WHERE project_id = ?1 AND role = 'owner'",
            [project_id.as_str()],
            |row| row.get(0),
        )?)
    }

    /// Explicit role if granted. A project with no rows keeps the legacy
    /// shared-access behaviour (both operators are owners). Once access rows
    /// exist, an ungranted operator has no role (view-only shared registry).
    pub fn effective_project_role(
        &self,
        project_id: &ProjectId,
        operator_id: &str,
    ) -> Result<Option<ProjectRole>> {
        let conn = self.conn()?;
        let explicit: Option<String> = conn
            .query_row(
                "SELECT role FROM project_access WHERE project_id = ?1 AND operator_id = ?2",
                params![project_id.as_str(), operator_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(role) = explicit {
            return Ok(ProjectRole::parse(&role));
        }
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM project_access WHERE project_id = ?1",
            [project_id.as_str()],
            |row| row.get(0),
        )?;
        Ok(if count == 0 {
            Some(ProjectRole::Owner)
        } else {
            None
        })
    }
}
