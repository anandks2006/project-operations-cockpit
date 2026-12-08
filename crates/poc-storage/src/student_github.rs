use crate::db::{parse_time, Storage};
use crate::error::{Result, StorageError};
use crate::support::record_activity;
use chrono::{DateTime, Utc};
use poc_core::activity::ActivityEvent;
use poc_core::actors::Actor;
use poc_core::domain::{GithubAuthorizationState, Student};
use poc_core::ids::StudentId;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudentGithubHistoryEntry {
    pub id: i64,
    pub student_id: StudentId,
    pub old_username: Option<String>,
    pub new_username: Option<String>,
    pub old_account_id: Option<String>,
    pub new_account_id: Option<String>,
    pub changed_by: String,
    pub reason: Option<String>,
    pub changed_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudentGithubIdentity {
    pub student_id: StudentId,
    pub username: Option<String>,
    pub account_id: Option<String>,
    pub profile_url: Option<String>,
    pub authorization_state: GithubAuthorizationState,
    pub last_checked_at: Option<DateTime<Utc>>,
}

impl From<&Student> for StudentGithubIdentity {
    fn from(student: &Student) -> Self {
        Self {
            student_id: student.id.clone(),
            username: student.github_username.clone(),
            account_id: student.github_account_id.clone(),
            profile_url: student.github_profile_url.clone(),
            authorization_state: student.github_authorization_state,
            last_checked_at: student.github_last_checked_at,
        }
    }
}

impl Storage {
    pub fn student_github_identity(
        &self,
        student_id: &StudentId,
    ) -> Result<Option<StudentGithubIdentity>> {
        Ok(self
            .get_student(student_id)?
            .map(|student| StudentGithubIdentity::from(&student)))
    }

    /// Records a public username lookup as a *candidate* only. This never
    /// establishes an authorized binding: the numeric account id is bound by
    /// [`Self::set_student_github_identity`] after authenticated verification.
    pub fn set_student_github_candidate(
        &self,
        student_id: &StudentId,
        username: &str,
        profile_url: &str,
        actor: &Actor,
    ) -> Result<Student> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM students WHERE id = ?1)",
            [student_id.as_str()],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(StorageError::NotFound {
                entity: "student",
                id: student_id.to_string(),
            });
        }
        let now = Utc::now();
        tx.execute(
            "UPDATE students SET
                github_username = ?2,
                github_profile_url = ?3,
                github_authorization_state = 'pending',
                github_last_checked_at = ?4,
                updated_at = ?4
             WHERE id = ?1",
            params![student_id.as_str(), username, profile_url, now.to_rfc3339()],
        )?;
        let activity = ActivityEvent::new(
            actor.clone(),
            "student",
            student_id.as_str(),
            "github_candidate_recorded",
            format!("GitHub candidate `{username}` recorded; authorization not yet verified"),
            now,
        );
        record_activity(&tx, &activity)?;
        tx.commit()?;
        drop(conn);
        self.get_student(student_id)?
            .ok_or_else(|| StorageError::NotFound {
                entity: "student",
                id: student_id.to_string(),
            })
    }

    /// Binds a verified GitHub account to a student. A username change is
    /// recorded but harmless; changing an already-bound numeric account id
    /// requires `allow_reassign` and is always audited.
    #[allow(clippy::too_many_arguments)]
    pub fn set_student_github_identity(
        &self,
        student_id: &StudentId,
        username: Option<&str>,
        account_id: Option<&str>,
        profile_url: Option<&str>,
        authorization_state: GithubAuthorizationState,
        actor: &Actor,
        reason: Option<&str>,
        allow_reassign: bool,
    ) -> Result<Student> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let current: Option<(String, Option<String>, Option<String>)> = tx
            .query_row(
                "SELECT display_name, github_username, github_account_id
                 FROM students WHERE id = ?1",
                [student_id.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((_, old_username, old_account_id)) = current else {
            return Err(StorageError::NotFound {
                entity: "student",
                id: student_id.to_string(),
            });
        };
        if let (Some(old), Some(new)) = (old_account_id.as_deref(), account_id) {
            if old != new && !allow_reassign {
                return Err(StorageError::InvalidState(format!(
                    "GitHub account reassignment from {old} to {new} requires explicit confirmation"
                )));
            }
        }

        let now = Utc::now();
        tx.execute(
            "UPDATE students SET
                github_username = ?2,
                github_account_id = ?3,
                github_profile_url = ?4,
                github_authorization_state = ?5,
                github_last_checked_at = ?6,
                updated_at = ?6
             WHERE id = ?1",
            params![
                student_id.as_str(),
                username,
                account_id,
                profile_url,
                authorization_state.as_str(),
                now.to_rfc3339()
            ],
        )?;

        if old_username.as_deref() != username || old_account_id.as_deref() != account_id {
            tx.execute(
                "INSERT INTO student_github_identity_history
                    (student_id, old_username, new_username, old_account_id, new_account_id,
                     changed_by, reason, changed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    student_id.as_str(),
                    old_username,
                    username,
                    old_account_id,
                    account_id,
                    actor.id,
                    reason,
                    now.to_rfc3339()
                ],
            )?;
            let activity = ActivityEvent::new(
                actor.clone(),
                "student",
                student_id.as_str(),
                "github_identity_updated",
                format!(
                    "GitHub identity set to {}{}",
                    username.unwrap_or("none"),
                    account_id
                        .map(|id| format!(" (account {id})"))
                        .unwrap_or_default()
                ),
                now,
            )
            .with_payload(json!({
                "old_username": old_username,
                "new_username": username,
                "old_account_id": old_account_id,
                "new_account_id": account_id,
                "reason": reason,
            }));
            record_activity(&tx, &activity)?;
        }

        tx.commit()?;
        drop(conn);
        self.get_student(student_id)?
            .ok_or_else(|| StorageError::NotFound {
                entity: "student",
                id: student_id.to_string(),
            })
    }

    pub fn student_github_history(
        &self,
        student_id: &StudentId,
    ) -> Result<Vec<StudentGithubHistoryEntry>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, student_id, old_username, new_username, old_account_id, new_account_id,
                    changed_by, reason, changed_at
             FROM student_github_identity_history
             WHERE student_id = ?1 ORDER BY id",
        )?;
        let entries = stmt
            .query_map([student_id.as_str()], |row| {
                Ok(StudentGithubHistoryEntry {
                    id: row.get(0)?,
                    student_id: StudentId::new(row.get::<_, String>(1)?)
                        .map_err(crate::registry::conv_err)?,
                    old_username: row.get(2)?,
                    new_username: row.get(3)?,
                    old_account_id: row.get(4)?,
                    new_account_id: row.get(5)?,
                    changed_by: row.get(6)?,
                    reason: row.get(7)?,
                    changed_at: parse_time(&row.get::<_, String>(8)?)
                        .map_err(crate::registry::conv_err)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(entries)
    }
}
