use crate::db::{parse_time, Storage};
use crate::error::Result;
use chrono::{DateTime, Utc};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFilter {
    pub id: String,
    pub operator_id: String,
    pub name: String,
    pub scope: String,
    pub query: String,
    pub created_at: DateTime<Utc>,
}

impl Storage {
    pub fn save_filter(
        &self,
        operator_id: &str,
        name: &str,
        scope: &str,
        query: &str,
    ) -> Result<SavedFilter> {
        let conn = self.conn()?;
        let filter = SavedFilter {
            id: format!("flt-{}", uuid::Uuid::new_v4().simple()),
            operator_id: operator_id.to_string(),
            name: name.to_string(),
            scope: scope.to_string(),
            query: query.to_string(),
            created_at: Utc::now(),
        };
        conn.execute(
            "INSERT INTO saved_filters (id, operator_id, name, scope, query, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                filter.id,
                filter.operator_id,
                filter.name,
                filter.scope,
                filter.query,
                filter.created_at.to_rfc3339()
            ],
        )?;
        Ok(filter)
    }

    pub fn list_saved_filters(&self, operator_id: &str) -> Result<Vec<SavedFilter>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, operator_id, name, scope, query, created_at
             FROM saved_filters WHERE operator_id = ?1 ORDER BY created_at DESC",
        )?;
        let filters = stmt
            .query_map([operator_id], |row| {
                Ok(SavedFilter {
                    id: row.get(0)?,
                    operator_id: row.get(1)?,
                    name: row.get(2)?,
                    scope: row.get(3)?,
                    query: row.get(4)?,
                    created_at: parse_time(&row.get::<_, String>(5)?)
                        .map_err(crate::registry::conv_err)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(filters)
    }

    pub fn get_saved_filter(&self, id: &str) -> Result<Option<SavedFilter>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                "SELECT id, operator_id, name, scope, query, created_at
                 FROM saved_filters WHERE id = ?1",
                [id],
                |row| {
                    Ok(SavedFilter {
                        id: row.get(0)?,
                        operator_id: row.get(1)?,
                        name: row.get(2)?,
                        scope: row.get(3)?,
                        query: row.get(4)?,
                        created_at: parse_time(&row.get::<_, String>(5)?)
                            .map_err(crate::registry::conv_err)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn delete_saved_filter(&self, id: &str) -> Result<bool> {
        let conn = self.conn()?;
        Ok(conn.execute("DELETE FROM saved_filters WHERE id = ?1", [id])? > 0)
    }
}
