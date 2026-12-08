use crate::db::parse_time;
use crate::db::Storage;
use crate::error::Result;
use chrono::{DateTime, Utc};
use poc_core::ids::StudentId;
use rusqlite::params;
use serde::{Deserialize, Serialize};

/// Metadata for one local WebView2 profile. Never contains cookies, tokens,
/// or profile database bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserProfile {
    pub id: String,
    pub student_id: StudentId,
    pub github_account_id: Option<String>,
    pub operator_device_id: Option<String>,
    pub local_profile_key: String,
    pub status: String,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const COLUMNS: &str = "id, student_id, github_account_id, operator_device_id, local_profile_key,
                       status, last_used_at, created_at, updated_at";

impl Storage {
    pub fn browser_profile(
        &self,
        student_id: &StudentId,
        device_id: &str,
    ) -> Result<Option<BrowserProfile>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM browser_profiles
             WHERE student_id = ?1 AND operator_device_id = ?2"
        ))?;
        let mut rows = stmt.query(params![student_id.as_str(), device_id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let last_used: Option<String> = row.get(6)?;
        Ok(Some(BrowserProfile {
            id: row.get(0)?,
            student_id: StudentId::new(row.get::<_, String>(1)?)
                .map_err(crate::registry::conv_err)?,
            github_account_id: row.get(2)?,
            operator_device_id: row.get(3)?,
            local_profile_key: row.get(4)?,
            status: row.get(5)?,
            last_used_at: match last_used {
                Some(value) => Some(parse_time(&value).map_err(crate::registry::conv_err)?),
                None => None,
            },
            created_at: parse_time(&row.get::<_, String>(7)?).map_err(crate::registry::conv_err)?,
            updated_at: parse_time(&row.get::<_, String>(8)?).map_err(crate::registry::conv_err)?,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_browser_profile(
        &self,
        student_id: &StudentId,
        github_account_id: Option<&str>,
        device_id: &str,
        local_profile_key: &str,
        status: &str,
    ) -> Result<BrowserProfile> {
        let existing = self.browser_profile(student_id, device_id)?;
        let now = Utc::now().to_rfc3339();
        let conn = self.conn()?;
        match existing {
            Some(profile) => {
                conn.execute(
                    "UPDATE browser_profiles
                     SET github_account_id = ?2, local_profile_key = ?3, status = ?4,
                         last_used_at = ?5, updated_at = ?5
                     WHERE id = ?1",
                    params![
                        profile.id,
                        github_account_id,
                        local_profile_key,
                        status,
                        now
                    ],
                )?;
            }
            None => {
                conn.execute(
                    "INSERT INTO browser_profiles
                        (id, student_id, github_account_id, operator_device_id,
                         local_profile_key, status, last_used_at, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?7)",
                    params![
                        format!("brw-{}", uuid::Uuid::new_v4().simple()),
                        student_id.as_str(),
                        github_account_id,
                        device_id,
                        local_profile_key,
                        status,
                        now
                    ],
                )?;
            }
        }
        drop(conn);
        self.browser_profile(student_id, device_id)?.ok_or_else(|| {
            crate::error::StorageError::NotFound {
                entity: "browser profile",
                id: format!("{student_id}/{device_id}"),
            }
        })
    }

    pub fn set_browser_profile_status(
        &self,
        student_id: &StudentId,
        device_id: &str,
        status: &str,
    ) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "UPDATE browser_profiles SET status = ?3, updated_at = ?4
             WHERE student_id = ?1 AND operator_device_id = ?2",
            params![
                student_id.as_str(),
                device_id,
                status,
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(())
    }
}
