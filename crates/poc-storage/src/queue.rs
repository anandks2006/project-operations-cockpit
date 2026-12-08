use crate::db::{parse_time, Storage};
use crate::error::{Result, StorageError};
use crate::registry::conv_err;
use crate::support::{index_entity, record_activity};
use chrono::Utc;
use poc_core::actions::{ActionItem, ActionStatus, Severity};
use poc_core::activity::ActivityEvent;
use poc_core::actors::Actor;
use poc_core::domain::HandoffNote;
use poc_core::ids::{ActionItemId, NoteId, ProjectId};
use rusqlite::{params, Connection, OptionalExtension, Row};

const ACTION_COLUMNS: &str =
    "id, project_id, title, detail, source, severity, status, assigned_to, created_at, updated_at";
const NOTE_COLUMNS: &str =
    "id, project_id, author_id, author_type, author_name, inspected, found, action_taken, unresolved, next_step, created_at";

fn row_to_action(row: &Row<'_>) -> rusqlite::Result<ActionItem> {
    Ok(ActionItem {
        id: ActionItemId::new(row.get::<_, String>(0)?).map_err(conv_err)?,
        project_id: ProjectId::new(row.get::<_, String>(1)?).map_err(conv_err)?,
        title: row.get(2)?,
        detail: row.get(3)?,
        source: row.get(4)?,
        severity: crate::registry::parse_enum(row.get(5)?, Severity::parse, "severity")?,
        status: crate::registry::parse_enum(row.get(6)?, ActionStatus::parse, "action status")?,
        assigned_to: row.get(7)?,
        created_at: parse_time(&row.get::<_, String>(8)?).map_err(conv_err)?,
        updated_at: parse_time(&row.get::<_, String>(9)?).map_err(conv_err)?,
    })
}

fn row_to_note(row: &Row<'_>) -> rusqlite::Result<HandoffNote> {
    Ok(HandoffNote {
        id: NoteId::new(row.get::<_, String>(0)?).map_err(conv_err)?,
        project_id: ProjectId::new(row.get::<_, String>(1)?).map_err(conv_err)?,
        author: Actor {
            id: row.get(2)?,
            actor_type: crate::registry::parse_enum(
                row.get(3)?,
                crate::registry::parse_actor_type,
                "actor type",
            )?,
            display_name: row.get(4)?,
        },
        inspected: row.get(5)?,
        found: row.get(6)?,
        action_taken: row.get(7)?,
        unresolved: row.get(8)?,
        next_step: row.get(9)?,
        created_at: parse_time(&row.get::<_, String>(10)?).map_err(conv_err)?,
    })
}

/// Reads an action item for sync snapshot generation.
pub(crate) fn load_action(conn: &Connection, id: &str) -> Result<Option<ActionItem>> {
    Ok(conn
        .query_row(
            &format!("SELECT {ACTION_COLUMNS} FROM action_items WHERE id = ?1"),
            [id],
            row_to_action,
        )
        .optional()?)
}

/// Reads a handoff note for sync snapshot generation.
pub(crate) fn load_note(conn: &Connection, id: &str) -> Result<Option<HandoffNote>> {
    Ok(conn
        .query_row(
            &format!("SELECT {NOTE_COLUMNS} FROM handoff_notes WHERE id = ?1"),
            [id],
            row_to_note,
        )
        .optional()?)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionUpsert {
    pub id: ActionItemId,
    pub created: bool,
}

impl Storage {
    /// Creates an attention item, or refreshes the existing open item with
    /// the same project + source (dedupe) instead of piling up duplicates.
    pub fn upsert_action(&self, action: &ActionItem) -> Result<ActionUpsert> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM action_items
                 WHERE project_id = ?1 AND source = ?2
                   AND status NOT IN ('resolved', 'dismissed')",
                params![action.project_id.as_str(), action.source],
                |row| row.get(0),
            )
            .optional()?;

        if let Some(existing_id) = existing {
            tx.execute(
                "UPDATE action_items
                 SET title = ?2, detail = ?3, severity = ?4, updated_at = ?5
                 WHERE id = ?1",
                params![
                    existing_id,
                    action.title,
                    action.detail,
                    action.severity.as_str(),
                    Utc::now().to_rfc3339()
                ],
            )?;
            let id = ActionItemId::new(existing_id)?;
            index_entity(
                &tx,
                "action",
                id.as_str(),
                Some(action.project_id.as_str()),
                &action.title,
                &action.detail,
            )?;
            tx.commit()?;
            return Ok(ActionUpsert { id, created: false });
        }

        tx.execute(
            "INSERT INTO action_items
                (id, project_id, title, detail, source, severity, status, assigned_to,
                 created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                action.id.as_str(),
                action.project_id.as_str(),
                action.title,
                action.detail,
                action.source,
                action.severity.as_str(),
                action.status.as_str(),
                action.assigned_to,
                action.created_at.to_rfc3339(),
                action.updated_at.to_rfc3339(),
            ],
        )?;
        index_entity(
            &tx,
            "action",
            action.id.as_str(),
            Some(action.project_id.as_str()),
            &action.title,
            &action.detail,
        )?;
        let activity = ActivityEvent::new(
            Actor::automation("attention-queue"),
            "action",
            action.id.as_str(),
            "created",
            format!("Attention item created: {}", action.title),
            Utc::now(),
        )
        .for_project(action.project_id.clone());
        record_activity(&tx, &activity)?;
        tx.commit()?;
        Ok(ActionUpsert {
            id: action.id.clone(),
            created: true,
        })
    }

    pub fn get_action(&self, id: &ActionItemId) -> Result<Option<ActionItem>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!("SELECT {ACTION_COLUMNS} FROM action_items WHERE id = ?1"),
                [id.as_str()],
                row_to_action,
            )
            .optional()?)
    }

    pub fn list_actions(
        &self,
        status: Option<ActionStatus>,
        project_id: Option<&ProjectId>,
        limit: usize,
    ) -> Result<Vec<ActionItem>> {
        let conn = self.conn()?;
        let mut sql = format!("SELECT {ACTION_COLUMNS} FROM action_items WHERE 1 = 1");
        if status.is_some() {
            sql.push_str(" AND status = ?1");
        }
        if project_id.is_some() {
            sql.push_str(if status.is_some() {
                " AND project_id = ?2"
            } else {
                " AND project_id = ?1"
            });
        }
        sql.push_str(
            " ORDER BY CASE severity
                WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2
                WHEN 'low' THEN 3 ELSE 4 END, created_at DESC LIMIT ",
        );
        sql.push_str(&limit.to_string());

        let mut stmt = conn.prepare(&sql)?;
        let mut rows = match (status, project_id) {
            (Some(status), Some(project)) => {
                stmt.query(params![status.as_str(), project.as_str()])?
            }
            (Some(status), None) => stmt.query(params![status.as_str()])?,
            (None, Some(project)) => stmt.query(params![project.as_str()])?,
            (None, None) => stmt.query([])?,
        };
        let mut actions = Vec::new();
        while let Some(row) = rows.next()? {
            actions.push(row_to_action(row)?);
        }
        Ok(actions)
    }

    pub fn update_action_status(
        &self,
        id: &ActionItemId,
        next: ActionStatus,
        actor: &Actor,
    ) -> Result<ActionItem> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let mut action: ActionItem = tx
            .query_row(
                &format!("SELECT {ACTION_COLUMNS} FROM action_items WHERE id = ?1"),
                [id.as_str()],
                row_to_action,
            )
            .optional()?
            .ok_or_else(|| StorageError::NotFound {
                entity: "action item",
                id: id.to_string(),
            })?;
        action.apply_status(next, Utc::now())?;
        tx.execute(
            "UPDATE action_items SET status = ?2, updated_at = ?3 WHERE id = ?1",
            params![
                id.as_str(),
                action.status.as_str(),
                action.updated_at.to_rfc3339()
            ],
        )?;
        let activity = ActivityEvent::new(
            actor.clone(),
            "action",
            id.as_str(),
            "status_changed",
            format!(
                "Attention item {} -> {}",
                action.title,
                action.status.as_str()
            ),
            Utc::now(),
        )
        .for_project(action.project_id.clone());
        record_activity(&tx, &activity)?;
        tx.commit()?;
        Ok(action)
    }

    pub fn assign_action(
        &self,
        id: &ActionItemId,
        operator_id: Option<&str>,
        actor: &Actor,
    ) -> Result<()> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let project_id: Option<String> = tx
            .query_row(
                "SELECT project_id FROM action_items WHERE id = ?1",
                [id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(project_id) = project_id else {
            return Err(StorageError::NotFound {
                entity: "action item",
                id: id.to_string(),
            });
        };
        tx.execute(
            "UPDATE action_items SET assigned_to = ?2, updated_at = ?3 WHERE id = ?1",
            params![id.as_str(), operator_id, Utc::now().to_rfc3339()],
        )?;
        let activity = ActivityEvent::new(
            actor.clone(),
            "action",
            id.as_str(),
            "assigned",
            format!(
                "Attention item assigned to {}",
                operator_id.unwrap_or("nobody")
            ),
            Utc::now(),
        )
        .for_project(ProjectId::new(project_id)?);
        record_activity(&tx, &activity)?;
        tx.commit()?;
        Ok(())
    }

    pub fn open_action_count(&self) -> Result<i64> {
        let conn = self.conn()?;
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM action_items WHERE status NOT IN ('resolved', 'dismissed')",
            [],
            |row| row.get(0),
        )?)
    }

    /// Resolves the open attention item for a check source after the check
    /// passes again. Returns whether an item was resolved.
    pub fn resolve_action_by_source(
        &self,
        project_id: &ProjectId,
        source: &str,
        actor: &Actor,
    ) -> Result<bool> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let id: Option<String> = tx
            .query_row(
                "SELECT id FROM action_items
                 WHERE project_id = ?1 AND source = ?2
                   AND status NOT IN ('resolved', 'dismissed')",
                params![project_id.as_str(), source],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = id else {
            return Ok(false);
        };
        tx.execute(
            "UPDATE action_items SET status = 'resolved', updated_at = ?2 WHERE id = ?1",
            params![id, Utc::now().to_rfc3339()],
        )?;
        let activity = ActivityEvent::new(
            actor.clone(),
            "action",
            id.clone(),
            "auto_resolved",
            format!("Attention item auto-resolved: {source}"),
            Utc::now(),
        )
        .for_project(project_id.clone());
        record_activity(&tx, &activity)?;
        tx.commit()?;
        Ok(true)
    }

    // ------------------------------------------------------------- handoff notes

    pub fn add_handoff_note(&self, note: &HandoffNote) -> Result<()> {
        note.validate()?;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO handoff_notes
                (id, project_id, author_id, author_type, author_name, inspected, found,
                 action_taken, unresolved, next_step, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                note.id.as_str(),
                note.project_id.as_str(),
                note.author.id,
                note.author.actor_type.as_str(),
                note.author.display_name,
                note.inspected,
                note.found,
                note.action_taken,
                note.unresolved,
                note.next_step,
                note.created_at.to_rfc3339(),
            ],
        )?;
        index_entity(
            &tx,
            "note",
            note.id.as_str(),
            Some(note.project_id.as_str()),
            &format!("Handoff: {}", note.found),
            &format!(
                "{} {} {} {}",
                note.inspected, note.action_taken, note.unresolved, note.next_step
            ),
        )?;
        let activity = ActivityEvent::new(
            note.author.clone(),
            "note",
            note.id.as_str(),
            "created",
            format!("Handoff note: {}", note.found),
            Utc::now(),
        )
        .for_project(note.project_id.clone());
        record_activity(&tx, &activity)?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_handoff_notes(
        &self,
        project_id: &ProjectId,
        limit: usize,
    ) -> Result<Vec<HandoffNote>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {NOTE_COLUMNS} FROM handoff_notes
             WHERE project_id = ?1 ORDER BY created_at DESC LIMIT ?2"
        ))?;
        let notes = stmt
            .query_map(params![project_id.as_str(), limit as i64], row_to_note)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(notes)
    }
}
