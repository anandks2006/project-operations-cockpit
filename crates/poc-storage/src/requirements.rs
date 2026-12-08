use crate::db::{parse_time, Storage};
use crate::error::{Result, StorageError};
use crate::registry::{conv_err, parse_actor_type, parse_enum};
use crate::support::{index_entity, record_activity};
use chrono::{DateTime, Utc};
use poc_core::activity::ActivityEvent;
use poc_core::actors::{Actor, ActorType};
use poc_core::ids::{ProjectId, RequirementId, VerificationId};
use poc_core::requirements::{
    Priority, Requirement, RequirementStatus, VerificationMethod, VerificationRecord,
};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

const REQUIREMENT_COLUMNS: &str =
    "project_id, id, title, description, priority, status, prd_version, notes, created_at, updated_at";

fn row_to_requirement(row: &Row<'_>) -> rusqlite::Result<Requirement> {
    Ok(Requirement {
        project_id: ProjectId::new(row.get::<_, String>(0)?).map_err(conv_err)?,
        id: RequirementId::new(row.get::<_, String>(1)?).map_err(conv_err)?,
        title: row.get(2)?,
        description: row.get(3)?,
        priority: parse_enum(row.get(4)?, Priority::parse, "priority")?,
        status: parse_enum(row.get(5)?, RequirementStatus::parse, "requirement status")?,
        prd_version: row.get(6)?,
        notes: row.get(7)?,
        created_at: parse_time(&row.get::<_, String>(8)?).map_err(conv_err)?,
        updated_at: parse_time(&row.get::<_, String>(9)?).map_err(conv_err)?,
    })
}

/// Reads a requirement for sync snapshot generation.
pub(crate) fn load_requirement(
    conn: &Connection,
    project_id: &str,
    requirement_id: &str,
) -> Result<Option<Requirement>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {REQUIREMENT_COLUMNS} FROM requirements WHERE project_id = ?1 AND id = ?2"
            ),
            params![project_id, requirement_id],
            row_to_requirement,
        )
        .optional()?)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequirementHistoryEntry {
    pub id: i64,
    pub project_id: ProjectId,
    pub requirement_id: RequirementId,
    pub from_status: RequirementStatus,
    pub to_status: RequirementStatus,
    pub actor_id: String,
    pub actor_type: ActorType,
    pub evidence: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequirementLink {
    pub id: i64,
    pub project_id: ProjectId,
    pub requirement_id: RequirementId,
    pub link_type: String,
    pub link_value: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrdVersion {
    pub project_id: ProjectId,
    pub version: u32,
    pub content: String,
    pub imported_by: String,
    pub imported_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationSummary {
    pub id: VerificationId,
    pub performed_by_id: String,
    pub performed_by_type: ActorType,
    pub performed_by_name: String,
    pub method: VerificationMethod,
    pub evidence: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequirementDetail {
    pub requirement: Requirement,
    pub history: Vec<RequirementHistoryEntry>,
    pub links: Vec<RequirementLink>,
    pub verifications: Vec<VerificationSummary>,
}

impl Storage {
    pub fn upsert_requirement(&self, requirement: &Requirement, actor: &Actor) -> Result<()> {
        if requirement.title.trim().is_empty() {
            return Err(StorageError::Domain(poc_core::ValidationError::Empty {
                field: "requirement.title",
            }));
        }
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let existed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM requirements WHERE project_id = ?1 AND id = ?2)",
            params![requirement.project_id.as_str(), requirement.id.as_str()],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO requirements
                (project_id, id, title, description, priority, status, prd_version,
                 notes, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(project_id, id) DO UPDATE SET
                title = excluded.title,
                description = excluded.description,
                priority = excluded.priority,
                status = excluded.status,
                prd_version = excluded.prd_version,
                notes = excluded.notes,
                updated_at = excluded.updated_at",
            params![
                requirement.project_id.as_str(),
                requirement.id.as_str(),
                requirement.title,
                requirement.description,
                requirement.priority.as_str(),
                requirement.status.as_str(),
                requirement.prd_version,
                requirement.notes,
                requirement.created_at.to_rfc3339(),
                requirement.updated_at.to_rfc3339(),
            ],
        )?;
        index_entity(
            &tx,
            "requirement",
            requirement.id.as_str(),
            Some(requirement.project_id.as_str()),
            &format!("{} {}", requirement.id, requirement.title),
            &format!("{} {}", requirement.description, requirement.notes),
        )?;
        let activity = ActivityEvent::new(
            actor.clone(),
            "requirement",
            requirement.id.as_str(),
            if existed { "updated" } else { "created" },
            format!(
                "Requirement {} {}",
                requirement.id,
                if existed { "updated" } else { "created" }
            ),
            Utc::now(),
        )
        .for_project(requirement.project_id.clone());
        record_activity(&tx, &activity)?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_requirement(
        &self,
        project_id: &ProjectId,
        requirement_id: &RequirementId,
    ) -> Result<Option<Requirement>> {
        let conn = self.conn()?;
        let requirement = conn
            .query_row(
                &format!(
                    "SELECT {REQUIREMENT_COLUMNS} FROM requirements WHERE project_id = ?1 AND id = ?2"
                ),
                params![project_id.as_str(), requirement_id.as_str()],
                row_to_requirement,
            )
            .optional()?;
        Ok(requirement)
    }

    pub fn list_requirements(&self, project_id: &ProjectId) -> Result<Vec<Requirement>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {REQUIREMENT_COLUMNS} FROM requirements WHERE project_id = ?1 ORDER BY id"
        ))?;
        let requirements = stmt
            .query_map([project_id.as_str()], row_to_requirement)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(requirements)
    }

    pub fn requirement_status_counts(&self) -> Result<Vec<(String, i64)>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT status, COUNT(*) FROM requirements GROUP BY status ORDER BY status")?;
        let counts = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(counts)
    }

    /// Applies a status change with the core verification rules, records
    /// history, stores verification evidence, and writes an activity record
    /// in one transaction.
    pub fn transition_requirement(
        &self,
        project_id: &ProjectId,
        requirement_id: &RequirementId,
        next: RequirementStatus,
        actor: &Actor,
        verification: Option<&VerificationRecord>,
    ) -> Result<Requirement> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let mut requirement: Requirement = tx
            .query_row(
                &format!(
                    "SELECT {REQUIREMENT_COLUMNS} FROM requirements WHERE project_id = ?1 AND id = ?2"
                ),
                params![project_id.as_str(), requirement_id.as_str()],
                row_to_requirement,
            )
            .optional()?
            .ok_or_else(|| StorageError::NotFound {
                entity: "requirement",
                id: requirement_id.to_string(),
            })?;

        let (from, to) = requirement.apply_status(next, actor, verification, Utc::now())?;

        tx.execute(
            "UPDATE requirements SET status = ?3, updated_at = ?4
             WHERE project_id = ?1 AND id = ?2",
            params![
                project_id.as_str(),
                requirement_id.as_str(),
                to.as_str(),
                requirement.updated_at.to_rfc3339()
            ],
        )?;

        if let Some(verification) = verification {
            verification.validate()?;
            tx.execute(
                "INSERT INTO verification_records
                    (id, project_id, requirement_id, performed_by_id, performed_by_type,
                     performed_by_name, method, evidence, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    verification.id.as_str(),
                    verification.project_id.as_str(),
                    verification.requirement_id.as_str(),
                    verification.performed_by.id,
                    verification.performed_by.actor_type.as_str(),
                    verification.performed_by.display_name,
                    verification.method.as_str(),
                    verification.evidence,
                    verification.created_at.to_rfc3339(),
                ],
            )?;
        }

        tx.execute(
            "INSERT INTO requirement_history
                (project_id, requirement_id, from_status, to_status, actor_id,
                 actor_type, evidence, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                project_id.as_str(),
                requirement_id.as_str(),
                from.as_str(),
                to.as_str(),
                actor.id,
                actor.actor_type.as_str(),
                verification.map(|v| v.evidence.clone()),
                Utc::now().to_rfc3339(),
            ],
        )?;

        let activity = ActivityEvent::new(
            actor.clone(),
            "requirement",
            requirement_id.as_str(),
            "status_changed",
            format!("Requirement {requirement_id} status {from} -> {to}"),
            Utc::now(),
        )
        .for_project(project_id.clone())
        .with_payload(serde_json::json!({
            "old_value": from.as_str(),
            "new_value": to.as_str(),
            "verified_by": verification.map(|v| v.performed_by.id.clone()),
        }));
        record_activity(&tx, &activity)?;
        index_entity(
            &tx,
            "requirement",
            requirement_id.as_str(),
            Some(project_id.as_str()),
            &format!("{} {}", requirement.id, requirement.title),
            &format!("{} {}", requirement.description, requirement.notes),
        )?;
        tx.commit()?;
        Ok(requirement)
    }

    pub fn add_requirement_link(
        &self,
        project_id: &ProjectId,
        requirement_id: &RequirementId,
        link_type: &str,
        link_value: &str,
        actor: &Actor,
    ) -> Result<()> {
        if !matches!(link_type, "pr" | "commit" | "test" | "evidence") {
            return Err(StorageError::InvalidState(format!(
                "unsupported requirement link type: {link_type}"
            )));
        }
        let conn = self.conn()?;
        conn.execute(
            "INSERT OR IGNORE INTO requirement_links
                (project_id, requirement_id, link_type, link_value, created_by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                project_id.as_str(),
                requirement_id.as_str(),
                link_type,
                link_value,
                actor.id,
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(())
    }

    pub fn list_requirement_links(
        &self,
        project_id: &ProjectId,
        requirement_id: &RequirementId,
    ) -> Result<Vec<RequirementLink>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, requirement_id, link_type, link_value, created_by, created_at
             FROM requirement_links WHERE project_id = ?1 AND requirement_id = ?2 ORDER BY id",
        )?;
        let links = stmt
            .query_map(
                params![project_id.as_str(), requirement_id.as_str()],
                |row| {
                    Ok(RequirementLink {
                        id: row.get(0)?,
                        project_id: ProjectId::new(row.get::<_, String>(1)?).map_err(conv_err)?,
                        requirement_id: RequirementId::new(row.get::<_, String>(2)?)
                            .map_err(conv_err)?,
                        link_type: row.get(3)?,
                        link_value: row.get(4)?,
                        created_by: row.get(5)?,
                        created_at: parse_time(&row.get::<_, String>(6)?).map_err(conv_err)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(links)
    }

    pub fn requirement_history(
        &self,
        project_id: &ProjectId,
        requirement_id: &RequirementId,
    ) -> Result<Vec<RequirementHistoryEntry>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, project_id, requirement_id, from_status, to_status, actor_id,
                    actor_type, evidence, created_at
             FROM requirement_history
             WHERE project_id = ?1 AND requirement_id = ?2 ORDER BY id",
        )?;
        let history = stmt
            .query_map(
                params![project_id.as_str(), requirement_id.as_str()],
                |row| {
                    Ok(RequirementHistoryEntry {
                        id: row.get(0)?,
                        project_id: ProjectId::new(row.get::<_, String>(1)?).map_err(conv_err)?,
                        requirement_id: RequirementId::new(row.get::<_, String>(2)?)
                            .map_err(conv_err)?,
                        from_status: parse_enum(
                            row.get(3)?,
                            RequirementStatus::parse,
                            "requirement status",
                        )?,
                        to_status: parse_enum(
                            row.get(4)?,
                            RequirementStatus::parse,
                            "requirement status",
                        )?,
                        actor_id: row.get(5)?,
                        actor_type: parse_enum(row.get(6)?, parse_actor_type, "actor type")?,
                        evidence: row.get(7)?,
                        created_at: parse_time(&row.get::<_, String>(8)?).map_err(conv_err)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(history)
    }

    pub fn list_verifications(
        &self,
        project_id: &ProjectId,
        requirement_id: &RequirementId,
    ) -> Result<Vec<VerificationSummary>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, performed_by_id, performed_by_type, performed_by_name, method,
                    evidence, created_at
             FROM verification_records
             WHERE project_id = ?1 AND requirement_id = ?2 ORDER BY created_at",
        )?;
        let records = stmt
            .query_map(
                params![project_id.as_str(), requirement_id.as_str()],
                |row| {
                    Ok(VerificationSummary {
                        id: VerificationId::new(row.get::<_, String>(0)?).map_err(conv_err)?,
                        performed_by_id: row.get(1)?,
                        performed_by_type: parse_enum(row.get(2)?, parse_actor_type, "actor type")?,
                        performed_by_name: row.get(3)?,
                        method: parse_enum(
                            row.get(4)?,
                            VerificationMethod::parse,
                            "verification method",
                        )?,
                        evidence: row.get(5)?,
                        created_at: parse_time(&row.get::<_, String>(6)?).map_err(conv_err)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(records)
    }

    pub fn requirement_detail(
        &self,
        project_id: &ProjectId,
        requirement_id: &RequirementId,
    ) -> Result<Option<RequirementDetail>> {
        let Some(requirement) = self.get_requirement(project_id, requirement_id)? else {
            return Ok(None);
        };
        Ok(Some(RequirementDetail {
            requirement,
            history: self.requirement_history(project_id, requirement_id)?,
            links: self.list_requirement_links(project_id, requirement_id)?,
            verifications: self.list_verifications(project_id, requirement_id)?,
        }))
    }

    /// Saves an immutable PRD version. Versions are append-only so history
    /// can always be compared.
    pub fn save_prd_version(
        &self,
        project_id: &ProjectId,
        content: &str,
        actor: &Actor,
    ) -> Result<PrdVersion> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let next: u32 = tx.query_row(
            "SELECT COALESCE(MAX(version), 0) + 1 FROM prd_versions WHERE project_id = ?1",
            [project_id.as_str()],
            |row| row.get(0),
        )?;
        let previous: Option<String> = tx
            .query_row(
                "SELECT content FROM prd_versions WHERE project_id = ?1 AND version = ?2",
                params![project_id.as_str(), next.saturating_sub(1)],
                |row| row.get(0),
            )
            .optional()?;
        let imported_at = Utc::now();
        tx.execute(
            "INSERT INTO prd_versions (project_id, version, content, imported_by, imported_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                project_id.as_str(),
                next,
                content,
                actor.id,
                imported_at.to_rfc3339()
            ],
        )?;
        let activity = ActivityEvent::new(
            actor.clone(),
            "prd",
            project_id.as_str(),
            "version_imported",
            format!("PRD version {next} imported"),
            Utc::now(),
        )
        .for_project(project_id.clone());
        record_activity(&tx, &activity)?;
        tx.commit()?;
        drop(conn);

        // A revision that changes or removes already-tracked requirements is
        // an operational event: notify the operators.
        if let Some(previous) = previous {
            let diff = poc_core::diff_requirements(&previous, content);
            if !diff.changed.is_empty() || !diff.removed.is_empty() {
                let mut parts = Vec::new();
                if !diff.changed.is_empty() {
                    parts.push(format!(
                        "changed: {}",
                        diff.changed
                            .iter()
                            .map(|entry| entry.id.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                if !diff.removed.is_empty() {
                    parts.push(format!(
                        "removed: {}",
                        diff.removed
                            .iter()
                            .map(|entry| entry.id.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                self.create_notification(
                    "prd_change",
                    &format!("PRD v{next} changes existing requirements"),
                    &parts.join("; "),
                    Some(project_id),
                )?;
            }
        }

        Ok(PrdVersion {
            project_id: project_id.clone(),
            version: next,
            content: content.to_string(),
            imported_by: actor.id.clone(),
            imported_at,
        })
    }

    pub fn list_prd_versions(&self, project_id: &ProjectId) -> Result<Vec<PrdVersion>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT project_id, version, content, imported_by, imported_at
             FROM prd_versions WHERE project_id = ?1 ORDER BY version DESC",
        )?;
        let versions = stmt
            .query_map([project_id.as_str()], |row| {
                Ok(PrdVersion {
                    project_id: ProjectId::new(row.get::<_, String>(0)?).map_err(conv_err)?,
                    version: row.get(1)?,
                    content: row.get(2)?,
                    imported_by: row.get(3)?,
                    imported_at: parse_time(&row.get::<_, String>(4)?).map_err(conv_err)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(versions)
    }
}
