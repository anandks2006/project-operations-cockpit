use crate::db::{bool_to_int, parse_time, Storage};
use crate::error::{Result, StorageError};
use crate::models::GithubIdentity;
use crate::support::{index_entity, record_activity};
use chrono::Utc;
use poc_core::activity::ActivityEvent;
use poc_core::actors::{Actor, ActorType};
use poc_core::domain::{
    GithubAuthorizationState, Milestone, MilestoneStatus, Project, ProjectStatus, RepositoryLink,
    Student,
};
use poc_core::ids::{MilestoneId, ProjectId, RepositoryId, StudentId};
use rusqlite::{params, Connection, OptionalExtension, Row};

pub(crate) const STUDENT_COLUMNS: &str =
    "id, display_name, alias, contact_ref, notes, archived, github_username, github_account_id, github_profile_url, github_authorization_state, github_last_checked_at, created_at, updated_at, intake_status";
pub(crate) const PROJECT_COLUMNS: &str =
    "id, name, description, status, owner_id, reviewer_id, tech_stack, notes, archived, created_at, updated_at";
pub(crate) const REPOSITORY_COLUMNS: &str =
    "id, project_id, provider, owner, name, url, default_branch, identity_ref, archived, created_at, updated_at";
pub(crate) const MILESTONE_COLUMNS: &str =
    "id, project_id, title, due_at, status, created_at, updated_at";

pub(crate) fn conv_err<E>(error: E) -> rusqlite::Error
where
    E: std::error::Error + Send + Sync + 'static,
{
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
}

pub(crate) fn parse_enum<T>(
    value: String,
    parser: impl FnOnce(&str) -> Option<T>,
    field: &'static str,
) -> rusqlite::Result<T> {
    parser(&value)
        .ok_or_else(|| conv_err(StorageError::Corrupt(format!("unknown {field}: {value}"))))
}

pub(crate) fn parse_actor_type(value: &str) -> Option<ActorType> {
    match value {
        "operator" => Some(ActorType::Operator),
        "automation" => Some(ActorType::Automation),
        "agent" => Some(ActorType::Agent),
        _ => None,
    }
}

fn row_to_student(row: &Row<'_>) -> rusqlite::Result<Student> {
    let last_checked: Option<String> = row.get(10)?;
    Ok(Student {
        id: StudentId::new(row.get::<_, String>(0)?).map_err(conv_err)?,
        display_name: row.get(1)?,
        alias: row.get(2)?,
        contact_ref: row.get(3)?,
        notes: row.get(4)?,
        archived: row.get::<_, i64>(5)? != 0,
        github_username: row.get(6)?,
        github_account_id: row.get(7)?,
        github_profile_url: row.get(8)?,
        github_authorization_state: parse_enum(
            row.get(9)?,
            GithubAuthorizationState::parse,
            "GitHub authorization state",
        )?,
        github_last_checked_at: match last_checked {
            Some(value) => Some(parse_time(&value).map_err(conv_err)?),
            None => None,
        },
        created_at: parse_time(&row.get::<_, String>(11)?).map_err(conv_err)?,
        updated_at: parse_time(&row.get::<_, String>(12)?).map_err(conv_err)?,
        intake_status: row.get(13)?,
    })
}

fn row_to_project(row: &Row<'_>) -> rusqlite::Result<Project> {
    let tech_stack: String = row.get(6)?;
    Ok(Project {
        id: ProjectId::new(row.get::<_, String>(0)?).map_err(conv_err)?,
        name: row.get(1)?,
        description: row.get(2)?,
        status: parse_enum(row.get(3)?, ProjectStatus::parse, "project status")?,
        owner_id: row.get(4)?,
        reviewer_id: row.get(5)?,
        tech_stack: serde_json::from_str(&tech_stack).map_err(conv_err)?,
        notes: row.get(7)?,
        archived: row.get::<_, i64>(8)? != 0,
        student_ids: Vec::new(),
        created_at: parse_time(&row.get::<_, String>(9)?).map_err(conv_err)?,
        updated_at: parse_time(&row.get::<_, String>(10)?).map_err(conv_err)?,
    })
}

fn row_to_repository(row: &Row<'_>) -> rusqlite::Result<RepositoryLink> {
    Ok(RepositoryLink {
        id: RepositoryId::new(row.get::<_, String>(0)?).map_err(conv_err)?,
        project_id: ProjectId::new(row.get::<_, String>(1)?).map_err(conv_err)?,
        provider: row.get(2)?,
        owner: row.get(3)?,
        name: row.get(4)?,
        url: row.get(5)?,
        default_branch: row.get(6)?,
        identity_ref: row.get(7)?,
        archived: row.get::<_, i64>(8)? != 0,
        created_at: parse_time(&row.get::<_, String>(9)?).map_err(conv_err)?,
        updated_at: parse_time(&row.get::<_, String>(10)?).map_err(conv_err)?,
    })
}

fn row_to_milestone(row: &Row<'_>) -> rusqlite::Result<Milestone> {
    let due: Option<String> = row.get(3)?;
    Ok(Milestone {
        id: MilestoneId::new(row.get::<_, String>(0)?).map_err(conv_err)?,
        project_id: ProjectId::new(row.get::<_, String>(1)?).map_err(conv_err)?,
        title: row.get(2)?,
        due_at: match due {
            Some(value) => Some(parse_time(&value).map_err(conv_err)?),
            None => None,
        },
        status: parse_enum(row.get(4)?, MilestoneStatus::parse, "milestone status")?,
        created_at: parse_time(&row.get::<_, String>(5)?).map_err(conv_err)?,
        updated_at: parse_time(&row.get::<_, String>(6)?).map_err(conv_err)?,
    })
}

fn student_ids_for(conn: &Connection, project_id: &str) -> Result<Vec<StudentId>> {
    let mut stmt = conn.prepare(
        "SELECT student_id FROM project_students WHERE project_id = ?1 ORDER BY student_id",
    )?;
    let ids = stmt
        .query_map([project_id], |row| {
            StudentId::new(row.get::<_, String>(0)?).map_err(conv_err)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids)
}

/// Reads a student row for sync snapshot generation.
pub(crate) fn load_student(conn: &Connection, id: &str) -> Result<Option<Student>> {
    Ok(conn
        .query_row(
            &format!("SELECT {STUDENT_COLUMNS} FROM students WHERE id = ?1"),
            [id],
            row_to_student,
        )
        .optional()?)
}

/// Reads a project row (with student links) for sync snapshot generation.
pub(crate) fn load_project(conn: &Connection, id: &str) -> Result<Option<Project>> {
    let mut project = conn
        .query_row(
            &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
            [id],
            row_to_project,
        )
        .optional()?;
    if let Some(project) = project.as_mut() {
        project.student_ids = student_ids_for(conn, id)?;
    }
    Ok(project)
}

impl Storage {
    // ---------------------------------------------------------------- students

    pub fn upsert_student(&self, student: &Student, actor: &Actor) -> Result<()> {
        student.validate()?;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let existed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM students WHERE id = ?1)",
            [student.id.as_str()],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO students
                (id, display_name, alias, contact_ref, notes, archived, github_username,
                 github_account_id, github_profile_url, github_authorization_state,
                 github_last_checked_at, created_at, updated_at, intake_status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET
                display_name = excluded.display_name,
                alias = excluded.alias,
                contact_ref = excluded.contact_ref,
                notes = excluded.notes,
                archived = excluded.archived,
                github_username = excluded.github_username,
                github_account_id = excluded.github_account_id,
                github_profile_url = excluded.github_profile_url,
                github_authorization_state = excluded.github_authorization_state,
                github_last_checked_at = excluded.github_last_checked_at,
                intake_status = excluded.intake_status,
                updated_at = excluded.updated_at",
            params![
                student.id.as_str(),
                student.display_name,
                student.alias,
                student.contact_ref,
                student.notes,
                bool_to_int(student.archived),
                student.github_username,
                student.github_account_id,
                student.github_profile_url,
                student.github_authorization_state.as_str(),
                student.github_last_checked_at.map(|t| t.to_rfc3339()),
                student.created_at.to_rfc3339(),
                student.updated_at.to_rfc3339(),
                student.intake_status,
            ],
        )?;
        index_entity(
            &tx,
            "student",
            student.id.as_str(),
            None,
            &student.display_name,
            &format!(
                "{} {}",
                student.alias.as_deref().unwrap_or_default(),
                student.notes
            ),
        )?;
        let activity = ActivityEvent::new(
            actor.clone(),
            "student",
            student.id.as_str(),
            if existed { "updated" } else { "created" },
            format!(
                "Student {} {}",
                student.display_name,
                if existed { "updated" } else { "created" }
            ),
            Utc::now(),
        );
        record_activity(&tx, &activity)?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_student(&self, id: &StudentId) -> Result<Option<Student>> {
        let conn = self.conn()?;
        let student = conn
            .query_row(
                &format!("SELECT {STUDENT_COLUMNS} FROM students WHERE id = ?1"),
                [id.as_str()],
                row_to_student,
            )
            .optional()?;
        Ok(student)
    }

    pub fn list_students(&self, include_archived: bool) -> Result<Vec<Student>> {
        let conn = self.conn()?;
        let sql = if include_archived {
            format!("SELECT {STUDENT_COLUMNS} FROM students ORDER BY display_name")
        } else {
            format!(
                "SELECT {STUDENT_COLUMNS} FROM students WHERE archived = 0 ORDER BY display_name"
            )
        };
        let mut stmt = conn.prepare(&sql)?;
        let students = stmt
            .query_map([], row_to_student)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(students)
    }

    pub fn set_student_archived(&self, id: &StudentId, archived: bool) -> Result<()> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "UPDATE students SET archived = ?2, updated_at = ?3 WHERE id = ?1",
            params![id.as_str(), bool_to_int(archived), Utc::now().to_rfc3339()],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound {
                entity: "student",
                id: id.to_string(),
            });
        }
        Ok(())
    }

    // ---------------------------------------------------------------- projects

    pub fn upsert_project(&self, project: &Project, actor: &Actor) -> Result<()> {
        project.validate()?;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let existed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1)",
            [project.id.as_str()],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO projects
                (id, name, description, status, owner_id, reviewer_id, tech_stack, notes,
                 archived, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                status = excluded.status,
                owner_id = excluded.owner_id,
                reviewer_id = excluded.reviewer_id,
                tech_stack = excluded.tech_stack,
                notes = excluded.notes,
                archived = excluded.archived,
                updated_at = excluded.updated_at",
            params![
                project.id.as_str(),
                project.name,
                project.description,
                project.status.as_str(),
                project.owner_id,
                project.reviewer_id,
                serde_json::to_string(&project.tech_stack)?,
                project.notes,
                bool_to_int(project.archived),
                project.created_at.to_rfc3339(),
                project.updated_at.to_rfc3339(),
            ],
        )?;
        tx.execute(
            "DELETE FROM project_students WHERE project_id = ?1",
            [project.id.as_str()],
        )?;
        for student_id in &project.student_ids {
            tx.execute(
                "INSERT INTO project_students (project_id, student_id) VALUES (?1, ?2)",
                params![project.id.as_str(), student_id.as_str()],
            )?;
        }
        index_entity(
            &tx,
            "project",
            project.id.as_str(),
            Some(project.id.as_str()),
            &project.name,
            &format!(
                "{} {} {}",
                project.description,
                project.tech_stack.join(" "),
                project.notes
            ),
        )?;
        let activity = ActivityEvent::new(
            actor.clone(),
            "project",
            project.id.as_str(),
            if existed { "updated" } else { "created" },
            format!(
                "Project {} {} (status: {})",
                project.name,
                if existed { "updated" } else { "created" },
                project.status
            ),
            Utc::now(),
        )
        .for_project(project.id.clone());
        record_activity(&tx, &activity)?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_project(&self, id: &ProjectId) -> Result<Option<Project>> {
        let conn = self.conn()?;
        let mut project = conn
            .query_row(
                &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
                [id.as_str()],
                row_to_project,
            )
            .optional()?;
        if let Some(project) = project.as_mut() {
            project.student_ids = student_ids_for(&conn, id.as_str())?;
        }
        Ok(project)
    }

    pub fn list_projects(&self, include_archived: bool) -> Result<Vec<Project>> {
        let conn = self.conn()?;
        let sql = if include_archived {
            format!("SELECT {PROJECT_COLUMNS} FROM projects ORDER BY name")
        } else {
            format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE archived = 0 ORDER BY name")
        };
        let mut stmt = conn.prepare(&sql)?;
        let mut projects = stmt
            .query_map([], row_to_project)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for project in &mut projects {
            project.student_ids = student_ids_for(&conn, project.id.as_str())?;
        }
        Ok(projects)
    }

    pub fn set_project_status(
        &self,
        id: &ProjectId,
        status: ProjectStatus,
        actor: &Actor,
    ) -> Result<()> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let current: Option<String> = tx
            .query_row(
                "SELECT status FROM projects WHERE id = ?1",
                [id.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        let current = current.ok_or_else(|| StorageError::NotFound {
            entity: "project",
            id: id.to_string(),
        })?;
        let current_status = ProjectStatus::parse(&current).ok_or_else(|| {
            StorageError::Corrupt(format!("unknown project status stored: {current}"))
        })?;
        if !current_status.can_transition_to(status) {
            return Err(StorageError::InvalidState(format!(
                "project {id} cannot move from {current_status} to {status}"
            )));
        }
        tx.execute(
            "UPDATE projects SET status = ?2, updated_at = ?3 WHERE id = ?1",
            params![id.as_str(), status.as_str(), Utc::now().to_rfc3339()],
        )?;
        let activity = ActivityEvent::new(
            actor.clone(),
            "project",
            id.as_str(),
            "status_changed",
            format!("Project status changed {current_status} -> {status}"),
            Utc::now(),
        )
        .for_project(id.clone())
        .with_payload(serde_json::json!({
            "old_value": current_status.as_str(),
            "new_value": status.as_str(),
        }));
        record_activity(&tx, &activity)?;
        tx.commit()?;
        Ok(())
    }

    /// Counts projects per status, for the operations dashboard.
    pub fn project_status_counts(&self) -> Result<Vec<(String, i64)>> {
        let conn = self.conn()?;
        let mut stmt =
            conn.prepare("SELECT status, COUNT(*) FROM projects GROUP BY status ORDER BY status")?;
        let counts = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(counts)
    }

    // ------------------------------------------------------------ repositories

    pub fn upsert_repository(&self, repo: &RepositoryLink, actor: &Actor) -> Result<()> {
        repo.validate()?;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let existed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM repositories WHERE id = ?1)",
            [repo.id.as_str()],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO repositories
                (id, project_id, provider, owner, name, url, default_branch, identity_ref,
                 archived, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                provider = excluded.provider,
                owner = excluded.owner,
                name = excluded.name,
                url = excluded.url,
                default_branch = excluded.default_branch,
                identity_ref = excluded.identity_ref,
                archived = excluded.archived,
                updated_at = excluded.updated_at",
            params![
                repo.id.as_str(),
                repo.project_id.as_str(),
                repo.provider,
                repo.owner,
                repo.name,
                repo.url,
                repo.default_branch,
                repo.identity_ref,
                bool_to_int(repo.archived),
                repo.created_at.to_rfc3339(),
                repo.updated_at.to_rfc3339(),
            ],
        )?;
        index_entity(
            &tx,
            "repository",
            repo.id.as_str(),
            Some(repo.project_id.as_str()),
            &repo.full_name(),
            &repo.url.clone().unwrap_or_default(),
        )?;
        let activity = ActivityEvent::new(
            actor.clone(),
            "repository",
            repo.id.as_str(),
            if existed { "updated" } else { "linked" },
            format!(
                "Repository {} {}",
                repo.full_name(),
                if existed { "updated" } else { "linked" }
            ),
            Utc::now(),
        )
        .for_project(repo.project_id.clone());
        record_activity(&tx, &activity)?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_repositories(&self, project_id: &ProjectId) -> Result<Vec<RepositoryLink>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {REPOSITORY_COLUMNS} FROM repositories WHERE project_id = ?1 ORDER BY owner, name"
        ))?;
        let repos = stmt
            .query_map([project_id.as_str()], row_to_repository)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(repos)
    }

    // -------------------------------------------------------------- milestones

    pub fn upsert_milestone(&self, milestone: &Milestone) -> Result<()> {
        milestone.validate()?;
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO milestones
                (id, project_id, title, due_at, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                due_at = excluded.due_at,
                status = excluded.status,
                updated_at = excluded.updated_at",
            params![
                milestone.id.as_str(),
                milestone.project_id.as_str(),
                milestone.title,
                milestone.due_at.map(|d| d.to_rfc3339()),
                milestone.status.as_str(),
                milestone.created_at.to_rfc3339(),
                milestone.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn list_milestones(&self, project_id: &ProjectId) -> Result<Vec<Milestone>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {MILESTONE_COLUMNS} FROM milestones WHERE project_id = ?1 ORDER BY due_at IS NULL, due_at"
        ))?;
        let milestones = stmt
            .query_map([project_id.as_str()], row_to_milestone)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(milestones)
    }

    /// Open milestones with a due date, soonest first.
    pub fn upcoming_milestones(&self, limit: usize) -> Result<Vec<Milestone>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {MILESTONE_COLUMNS} FROM milestones
             WHERE status = 'open' AND due_at IS NOT NULL
             ORDER BY due_at LIMIT ?1"
        ))?;
        let milestones = stmt
            .query_map([limit as i64], row_to_milestone)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(milestones)
    }

    // -------------------------------------------------------- github identities

    pub fn upsert_github_identity(&self, identity: &GithubIdentity) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO github_identities
                (id, operator_id, login, app_kind, credential_ref, permissions,
                 connected_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                operator_id = excluded.operator_id,
                login = excluded.login,
                app_kind = excluded.app_kind,
                credential_ref = excluded.credential_ref,
                permissions = excluded.permissions,
                status = excluded.status",
            params![
                identity.id,
                identity.operator_id,
                identity.login,
                identity.app_kind,
                identity.credential_ref,
                serde_json::to_string(&identity.permissions)?,
                identity.connected_at.to_rfc3339(),
                identity.status,
            ],
        )?;
        Ok(())
    }

    pub fn list_github_identities(&self) -> Result<Vec<GithubIdentity>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, operator_id, login, app_kind, credential_ref, permissions,
                    connected_at, status
             FROM github_identities ORDER BY operator_id, login",
        )?;
        let identities = stmt
            .query_map([], |row| {
                let connected: String = row.get(6)?;
                let permissions: String = row.get(5)?;
                Ok(GithubIdentity {
                    id: row.get(0)?,
                    operator_id: row.get(1)?,
                    login: row.get(2)?,
                    app_kind: row.get(3)?,
                    credential_ref: row.get(4)?,
                    permissions: serde_json::from_str(&permissions).map_err(conv_err)?,
                    connected_at: parse_time(&connected).map_err(conv_err)?,
                    status: row.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(identities)
    }

    pub fn set_github_identity_status(&self, id: &str, status: &str) -> Result<()> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "UPDATE github_identities SET status = ?2 WHERE id = ?1",
            params![id, status],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound {
                entity: "github identity",
                id: id.to_string(),
            });
        }
        Ok(())
    }
}
