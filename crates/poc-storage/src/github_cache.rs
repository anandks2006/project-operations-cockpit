use crate::db::Storage;
use crate::error::Result;
use crate::support::index_entity;
use chrono::Utc;
use poc_core::ids::ProjectId;

/// Searchable cache of GitHub inspection data (repository, branches,
/// commits, pull requests, issues). Populated when views are fetched; it is
/// not a source of truth and is not synchronized as events.
impl Storage {
    pub fn cache_github_entity(
        &self,
        entity_type: &str,
        entity_id: &str,
        project_id: &ProjectId,
        title: &str,
        body: &str,
    ) -> Result<()> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO github_cache
                (entity_type, entity_id, project_id, title, body, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                project_id = excluded.project_id,
                title = excluded.title,
                body = excluded.body,
                updated_at = excluded.updated_at",
            rusqlite::params![
                entity_type,
                entity_id,
                project_id.as_str(),
                title,
                body,
                Utc::now().to_rfc3339()
            ],
        )?;
        index_entity(
            &tx,
            entity_type,
            entity_id,
            Some(project_id.as_str()),
            title,
            body,
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn cached_github_count(&self, project_id: &ProjectId) -> Result<i64> {
        let conn = self.conn()?;
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM github_cache WHERE project_id = ?1",
            [project_id.as_str()],
            |row| row.get(0),
        )?)
    }
}
