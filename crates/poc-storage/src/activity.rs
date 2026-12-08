use crate::db::{parse_time, Storage};
use crate::error::Result;
use crate::registry::conv_err;
use poc_core::activity::ActivityEvent;
use poc_core::actors::Actor;
use poc_core::ids::{ActivityId, ProjectId};
use rusqlite::Row;

fn row_to_activity(row: &Row<'_>) -> rusqlite::Result<ActivityEvent> {
    let project_id: Option<String> = row.get(1)?;
    Ok(ActivityEvent {
        id: ActivityId::new(row.get::<_, String>(0)?).map_err(conv_err)?,
        project_id: match project_id {
            Some(id) => Some(ProjectId::new(id).map_err(conv_err)?),
            None => None,
        },
        actor: Actor {
            id: row.get(2)?,
            actor_type: crate::registry::parse_enum(
                row.get(3)?,
                crate::registry::parse_actor_type,
                "actor type",
            )?,
            display_name: row.get(4)?,
        },
        entity_type: row.get(5)?,
        entity_id: row.get(6)?,
        operation: row.get(7)?,
        summary: row.get(8)?,
        payload: serde_json::from_str(&row.get::<_, String>(9)?).map_err(conv_err)?,
        created_at: parse_time(&row.get::<_, String>(10)?).map_err(conv_err)?,
    })
}

impl Storage {
    pub fn list_activity(
        &self,
        limit: usize,
        project_id: Option<&ProjectId>,
    ) -> Result<Vec<ActivityEvent>> {
        let conn = self.conn()?;
        let base = "SELECT id, project_id, actor_id, actor_type, actor_name, entity_type,
                           entity_id, operation, summary, payload, created_at
                    FROM activity_events";
        let sql = match project_id {
            Some(_) => format!("{base} WHERE project_id = ?1 ORDER BY seq DESC LIMIT ?2"),
            None => format!("{base} ORDER BY seq DESC LIMIT ?1"),
        };
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = match project_id {
            Some(id) => stmt.query(rusqlite::params![id.as_str(), limit as i64])?,
            None => stmt.query(rusqlite::params![limit as i64])?,
        };
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            events.push(row_to_activity(row)?);
        }
        Ok(events)
    }

    pub fn activity_count(&self) -> Result<i64> {
        let conn = self.conn()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM activity_events", [], |row| row.get(0))?)
    }

    /// Appends an activity/audit record for work performed outside the
    /// registry repositories (Git operations, automation).
    pub fn record_activity_event(&self, activity: &ActivityEvent) -> Result<()> {
        let mut activity = activity.clone();
        // Device attribution is metadata carried in the payload, so older
        // replicas and pre-v15 databases keep reading these events unchanged.
        if let Some(device_id) = self.get_setting("device_id")? {
            match &mut activity.payload {
                serde_json::Value::Object(map) => {
                    map.entry("device_id")
                        .or_insert_with(|| serde_json::json!(device_id));
                }
                serde_json::Value::Null => {
                    activity.payload = serde_json::json!({ "device_id": device_id });
                }
                _ => {}
            }
        }
        let conn = self.conn()?;
        crate::support::record_activity(&conn, &activity)?;
        Ok(())
    }
}
