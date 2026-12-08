use crate::db::{parse_time, Storage};
use crate::error::Result;
use chrono::{DateTime, Utc};
use poc_core::ids::ProjectId;
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub project_id: Option<ProjectId>,
    pub created_at: DateTime<Utc>,
    pub read_at: Option<DateTime<Utc>>,
}

impl Storage {
    pub fn create_notification(
        &self,
        kind: &str,
        title: &str,
        body: &str,
        project_id: Option<&ProjectId>,
    ) -> Result<Notification> {
        let conn = self.conn()?;
        let notification = Notification {
            id: format!("ntf-{}", uuid::Uuid::new_v4().simple()),
            kind: kind.to_string(),
            title: title.to_string(),
            body: body.to_string(),
            project_id: project_id.cloned(),
            created_at: Utc::now(),
            read_at: None,
        };
        conn.execute(
            "INSERT INTO notifications (id, kind, title, body, project_id, created_at, read_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
            params![
                notification.id,
                notification.kind,
                notification.title,
                notification.body,
                notification.project_id.as_ref().map(|id| id.as_str()),
                notification.created_at.to_rfc3339()
            ],
        )?;
        Ok(notification)
    }

    pub fn list_notifications(&self, unread_only: bool, limit: usize) -> Result<Vec<Notification>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, kind, title, body, project_id, created_at, read_at
             FROM notifications
             WHERE (?1 = 0 OR read_at IS NULL)
             ORDER BY created_at DESC LIMIT ?2",
        )?;
        let notifications = stmt
            .query_map(
                params![if unread_only { 1 } else { 0 }, limit as i64],
                |row| {
                    let project_id: Option<String> = row.get(4)?;
                    let read_at: Option<String> = row.get(6)?;
                    Ok(Notification {
                        id: row.get(0)?,
                        kind: row.get(1)?,
                        title: row.get(2)?,
                        body: row.get(3)?,
                        project_id: match project_id {
                            Some(id) => {
                                Some(ProjectId::new(id).map_err(crate::registry::conv_err)?)
                            }
                            None => None,
                        },
                        created_at: parse_time(&row.get::<_, String>(5)?)
                            .map_err(crate::registry::conv_err)?,
                        read_at: match read_at {
                            Some(value) => {
                                Some(parse_time(&value).map_err(crate::registry::conv_err)?)
                            }
                            None => None,
                        },
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(notifications)
    }

    pub fn unread_notification_count(&self) -> Result<i64> {
        let conn = self.conn()?;
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM notifications WHERE read_at IS NULL",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn mark_notification_read(&self, id: &str) -> Result<bool> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "UPDATE notifications SET read_at = ?2 WHERE id = ?1 AND read_at IS NULL",
            params![id, Utc::now().to_rfc3339()],
        )?;
        Ok(changed > 0)
    }

    pub fn mark_all_notifications_read(&self) -> Result<usize> {
        let conn = self.conn()?;
        Ok(conn.execute(
            "UPDATE notifications SET read_at = ?1 WHERE read_at IS NULL",
            [Utc::now().to_rfc3339()],
        )?)
    }
}
