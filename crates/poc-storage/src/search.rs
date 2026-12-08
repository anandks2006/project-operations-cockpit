use crate::db::Storage;
use crate::error::Result;
use crate::models::SearchHit;

fn sanitize_fts_query(raw: &str) -> Option<String> {
    let terms: Vec<String> = raw
        .split_whitespace()
        .map(|term| {
            term.chars()
                .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
                .collect::<String>()
        })
        .filter(|term| !term.is_empty())
        .map(|term| format!("\"{}\"*", term.replace('"', "")))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" AND "))
    }
}

impl Storage {
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let Some(fts_query) = sanitize_fts_query(query) else {
            return Ok(Vec::new());
        };
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT entity_type, entity_id, project_id, title,
                    snippet(search_index, 4, '[', ']', '…', 12)
             FROM search_index
             WHERE search_index MATCH ?1
             ORDER BY rank
             LIMIT ?2",
        )?;
        let mut hits = stmt
            .query_map(rusqlite::params![fts_query, limit as i64], |row| {
                Ok(SearchHit {
                    entity_type: row.get(0)?,
                    entity_id: row.get(1)?,
                    project_id: row.get(2)?,
                    title: row.get(3)?,
                    snippet: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        // Operational activity lives outside the FTS index (it is an
        // append-only audit stream), so search it directly.
        let escaped = query
            .trim()
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        if !escaped.is_empty() {
            let pattern = format!("%{escaped}%");
            let remaining = limit.saturating_sub(hits.len()).max(1) as i64;
            let mut stmt = conn.prepare(
                "SELECT id, project_id, actor_name, operation, summary
                 FROM activity_events
                 WHERE summary LIKE ?1 ESCAPE '\\'
                    OR actor_name LIKE ?1 ESCAPE '\\'
                    OR operation LIKE ?1 ESCAPE '\\'
                 ORDER BY seq DESC LIMIT ?2",
            )?;
            let activities = stmt
                .query_map(rusqlite::params![pattern, remaining], |row| {
                    Ok(SearchHit {
                        entity_type: "activity".to_string(),
                        entity_id: row.get(0)?,
                        project_id: row.get(1)?,
                        title: row.get(4)?,
                        snippet: format!(
                            "{} · {}",
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?
                        ),
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            hits.extend(activities);
        }
        Ok(hits)
    }

    /// Rebuilds the FTS index from current records. Useful after import.
    pub fn rebuild_search_index(&self) -> Result<()> {
        let conn = self.conn()?;
        conn.execute("DELETE FROM search_index", [])?;
        conn.execute(
            "INSERT INTO search_index (entity_type, entity_id, project_id, title, body)
             SELECT 'student', id, NULL, display_name, COALESCE(alias,'') || ' ' || notes
             FROM students WHERE archived = 0",
            [],
        )?;
        conn.execute(
            "INSERT INTO search_index (entity_type, entity_id, project_id, title, body)
             SELECT 'project', id, id, name, description || ' ' || tech_stack || ' ' || notes
             FROM projects WHERE archived = 0",
            [],
        )?;
        conn.execute(
            "INSERT INTO search_index (entity_type, entity_id, project_id, title, body)
             SELECT 'requirement', id, project_id, id || ' ' || title, description || ' ' || notes
             FROM requirements",
            [],
        )?;
        conn.execute(
            "INSERT INTO search_index (entity_type, entity_id, project_id, title, body)
             SELECT 'action', id, project_id, title, detail FROM action_items
             WHERE status NOT IN ('resolved', 'dismissed')",
            [],
        )?;
        conn.execute(
            "INSERT INTO search_index (entity_type, entity_id, project_id, title, body)
             SELECT 'note', id, project_id, 'Handoff: ' || found,
                    inspected || ' ' || action_taken || ' ' || unresolved || ' ' || next_step
             FROM handoff_notes",
            [],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::sanitize_fts_query;

    #[test]
    fn fts_queries_are_sanitized() {
        assert_eq!(
            sanitize_fts_query("auth login"),
            Some("\"auth\"* AND \"login\"*".to_string())
        );
        assert_eq!(sanitize_fts_query("   !!!   "), None);
        assert_eq!(
            sanitize_fts_query("AUTH-001"),
            Some("\"AUTH-001\"*".to_string())
        );
    }
}
