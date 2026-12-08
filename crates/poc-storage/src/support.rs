use crate::error::Result;
use poc_core::activity::ActivityEvent;
use rusqlite::Connection;

/// Appends an activity/audit record inside the caller's transaction.
pub(crate) fn record_activity(conn: &Connection, activity: &ActivityEvent) -> Result<()> {
    conn.execute(
        "INSERT INTO activity_events
            (id, project_id, actor_id, actor_type, actor_name, entity_type, entity_id,
             operation, summary, payload, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params![
            activity.id.as_str(),
            activity.project_id.as_ref().map(|id| id.as_str()),
            activity.actor.id,
            activity.actor.actor_type.as_str(),
            activity.actor.display_name,
            activity.entity_type,
            activity.entity_id,
            activity.operation,
            activity.summary,
            serde_json::to_string(&activity.payload)?,
            activity.created_at.to_rfc3339(),
        ],
    )?;
    Ok(())
}

/// Replaces the search-index entry for an entity.
pub(crate) fn index_entity(
    conn: &Connection,
    entity_type: &str,
    entity_id: &str,
    project_id: Option<&str>,
    title: &str,
    body: &str,
) -> Result<()> {
    conn.execute(
        "DELETE FROM search_index WHERE entity_type = ?1 AND entity_id = ?2",
        rusqlite::params![entity_type, entity_id],
    )?;
    conn.execute(
        "INSERT INTO search_index (entity_type, entity_id, project_id, title, body)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![entity_type, entity_id, project_id, title, body],
    )?;
    Ok(())
}
