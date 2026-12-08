use crate::db::{parse_time, Storage};
use crate::error::Result;
use crate::registry::conv_err;
use crate::support::{index_entity, record_activity};
use chrono::Utc;
use poc_core::activity::ActivityEvent;
use poc_core::actors::Actor;
use poc_core::domain::{Workspace, WorkspaceState};
use poc_core::ids::ProjectId;
use rusqlite::{params, OptionalExtension, Row};

const WORKSPACE_COLUMNS: &str =
    "project_id, local_path, remote, active_branch, git_identity_name, git_identity_email,
     last_opened_at, dev_commands, env_refs, toolchain_notes, state, agent_config_ref, updated_at";

fn row_to_workspace(row: &Row<'_>) -> rusqlite::Result<Workspace> {
    let last_opened: Option<String> = row.get(6)?;
    let dev_commands: String = row.get(7)?;
    let env_refs: String = row.get(8)?;
    Ok(Workspace {
        project_id: ProjectId::new(row.get::<_, String>(0)?).map_err(conv_err)?,
        local_path: row.get(1)?,
        remote: row.get(2)?,
        active_branch: row.get(3)?,
        git_identity_name: row.get(4)?,
        git_identity_email: row.get(5)?,
        last_opened_at: match last_opened {
            Some(value) => Some(parse_time(&value).map_err(conv_err)?),
            None => None,
        },
        dev_commands: serde_json::from_str(&dev_commands).map_err(conv_err)?,
        env_refs: serde_json::from_str(&env_refs).map_err(conv_err)?,
        toolchain_notes: row.get(9)?,
        state: crate::registry::parse_enum(row.get(10)?, WorkspaceState::parse, "workspace state")?,
        agent_config_ref: row.get(11)?,
        updated_at: parse_time(&row.get::<_, String>(12)?).map_err(conv_err)?,
    })
}

impl Storage {
    pub fn upsert_workspace(&self, workspace: &Workspace, actor: &Actor) -> Result<()> {
        workspace.validate()?;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO workspaces
                (project_id, local_path, remote, active_branch, git_identity_name,
                 git_identity_email, last_opened_at, dev_commands, env_refs,
                 toolchain_notes, state, agent_config_ref, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(project_id) DO UPDATE SET
                local_path = excluded.local_path,
                remote = excluded.remote,
                active_branch = excluded.active_branch,
                git_identity_name = excluded.git_identity_name,
                git_identity_email = excluded.git_identity_email,
                last_opened_at = excluded.last_opened_at,
                dev_commands = excluded.dev_commands,
                env_refs = excluded.env_refs,
                toolchain_notes = excluded.toolchain_notes,
                state = excluded.state,
                agent_config_ref = excluded.agent_config_ref,
                updated_at = excluded.updated_at",
            params![
                workspace.project_id.as_str(),
                workspace.local_path,
                workspace.remote,
                workspace.active_branch,
                workspace.git_identity_name,
                workspace.git_identity_email,
                workspace.last_opened_at.map(|t| t.to_rfc3339()),
                serde_json::to_string(&workspace.dev_commands)?,
                serde_json::to_string(&workspace.env_refs)?,
                workspace.toolchain_notes,
                workspace.state.as_str(),
                workspace.agent_config_ref,
                workspace.updated_at.to_rfc3339(),
            ],
        )?;
        index_entity(
            &tx,
            "workspace",
            workspace.project_id.as_str(),
            Some(workspace.project_id.as_str()),
            &workspace.local_path,
            &workspace.toolchain_notes,
        )?;
        let activity = ActivityEvent::new(
            actor.clone(),
            "workspace",
            workspace.project_id.as_str(),
            "updated",
            format!("Workspace metadata updated: {}", workspace.local_path),
            Utc::now(),
        )
        .for_project(workspace.project_id.clone());
        record_activity(&tx, &activity)?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_workspace(&self, project_id: &ProjectId) -> Result<Option<Workspace>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!("SELECT {WORKSPACE_COLUMNS} FROM workspaces WHERE project_id = ?1"),
                [project_id.as_str()],
                row_to_workspace,
            )
            .optional()?)
    }

    pub fn list_workspaces(&self) -> Result<Vec<Workspace>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {WORKSPACE_COLUMNS} FROM workspaces ORDER BY last_opened_at DESC NULLS LAST, project_id"
        ))?;
        let workspaces = stmt
            .query_map([], row_to_workspace)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(workspaces)
    }

    pub fn set_workspace_state(&self, project_id: &ProjectId, state: WorkspaceState) -> Result<()> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "UPDATE workspaces SET state = ?2, updated_at = ?3 WHERE project_id = ?1",
            params![project_id.as_str(), state.as_str(), Utc::now().to_rfc3339()],
        )?;
        if changed == 0 {
            return Err(crate::error::StorageError::NotFound {
                entity: "workspace",
                id: project_id.to_string(),
            });
        }
        Ok(())
    }
}
