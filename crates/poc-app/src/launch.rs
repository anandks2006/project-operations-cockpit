//! Per-project agent launcher.
//!
//! Writes a workspace-local OpenCode MCP config pointing at this project (and
//! excludes it from Git via `.git/info/exclude`), then can start OpenCode in
//! the workspace so its file tools and the MCP session share one directory.

use poc_core::ids::ProjectId;
use poc_storage::Storage;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const MCP_TOOLS: &str = "project_context,list_requirements,get_requirement,list_actions,get_activity,project_workspace,list_github_identities,github_repository_overview,switch_github_identity,list_checks,git_status,git_diff,list_milestones,list_repositories,search_records,project_report,list_terminal_sessions,run_checks,create_action_item,add_handoff_note,queue_github_refresh";

#[derive(Clone, Debug, PartialEq)]
pub struct LaunchPlan {
    pub workspace: PathBuf,
    pub config_path: PathBuf,
    pub command: String,
    pub mcp_server: Value,
}

fn mcp_server_config(
    project_id: &ProjectId,
    data_dir: &Path,
    workspace: &Path,
) -> Result<Value, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    Ok(json!({
        "type": "local",
        "command": [
            executable.display().to_string(),
            "--data-dir",
            data_dir.display().to_string(),
            "mcp",
            "--project",
            project_id.as_str(),
            "--agent",
            "opencode",
            "--allow",
            MCP_TOOLS
        ],
        "cwd": workspace.display().to_string(),
        "protocol": "legacy"
    }))
}

/// Prepares (but does not start) an agent session in the project workspace.
/// Existing OpenCode configuration is merged, never clobbered.
pub fn prepare_launch(
    storage: &Storage,
    project_id: &ProjectId,
    data_dir: &Path,
) -> Result<LaunchPlan, String> {
    if storage
        .get_project(project_id)
        .map_err(|error| error.to_string())?
        .is_none()
    {
        return Err(format!("project {project_id} not found"));
    }
    let workspace = storage
        .get_workspace(project_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Configure a workspace for this project first".to_string())?;
    let workspace_path = PathBuf::from(&workspace.local_path);
    if !workspace_path.is_dir() {
        return Err(format!(
            "workspace directory does not exist: {}",
            workspace_path.display()
        ));
    }

    let mcp_server = mcp_server_config(project_id, data_dir, &workspace_path)?;
    let config_dir = workspace_path.join(".opencode");
    std::fs::create_dir_all(&config_dir).map_err(|error| error.to_string())?;
    let config_path = config_dir.join("opencode.json");

    let mut config: Value = if config_path.exists() {
        let text = std::fs::read_to_string(&config_path).map_err(|error| error.to_string())?;
        serde_json::from_str(&text).map_err(|error| {
            format!(
                "existing {} is not valid JSON ({error}); refusing to overwrite it",
                config_path.display()
            )
        })?
    } else {
        json!({})
    };
    if !config.is_object() {
        config = json!({});
    }
    config["$schema"] = json!("https://opencode.ai/config.json");
    if !config["mcp"].is_object() {
        config["mcp"] = json!({});
    }
    if !config["mcp"]["servers"].is_object() {
        config["mcp"]["servers"] = json!({});
    }
    config["mcp"]["servers"]["poc"] = mcp_server.clone();
    std::fs::write(
        &config_path,
        serde_json::to_vec_pretty(&config).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;

    // Keep the generated config out of the student's repository without
    // touching tracked files.
    let git_dir = workspace_path.join(".git");
    if git_dir.is_dir() {
        let exclude = git_dir.join("info").join("exclude");
        if let Some(parent) = exclude.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let existing = std::fs::read_to_string(&exclude).unwrap_or_default();
        if !existing.lines().any(|line| line.trim() == ".opencode/") {
            let mut content = existing;
            if !content.is_empty() && !content.ends_with('\n') {
                content.push('\n');
            }
            content.push_str(".opencode/\n");
            std::fs::write(&exclude, content).map_err(|error| error.to_string())?;
        }
    }

    Ok(LaunchPlan {
        command: format!("opencode \"{}\"", workspace_path.display()),
        workspace: workspace_path,
        config_path,
        mcp_server,
    })
}

/// Starts OpenCode in the workspace after preparing the config.
pub fn launch_project(
    storage: &Storage,
    project_id: &ProjectId,
    data_dir: &Path,
) -> Result<LaunchPlan, String> {
    let plan = prepare_launch(storage, project_id, data_dir)?;
    #[cfg(windows)]
    let mut command = {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "opencode"]);
        command.arg(&plan.workspace);
        command
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut command = std::process::Command::new("opencode");
        command.arg(&plan.workspace);
        command
    };
    command
        .spawn()
        .map_err(|error| format!("could not start OpenCode: {error}"))?;
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use poc_core::actors::Actor;
    use poc_core::domain::{Project, Workspace};

    fn setup() -> (tempfile::TempDir, Storage, ProjectId) {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("cockpit.sqlite3")).unwrap();
        storage.migrate().unwrap();
        let project_id = ProjectId::new("proj-1").unwrap();
        let project = Project::new(project_id.clone(), "Project", Utc::now());
        storage
            .upsert_project(&project, &Actor::operator_a())
            .unwrap();
        (directory, storage, project_id)
    }

    #[test]
    fn launch_prepares_workspace_local_config_and_git_exclusion() {
        let (directory, storage, project_id) = setup();
        let workspace = directory.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        std::process::Command::new("git")
            .arg("-C")
            .arg(&workspace)
            .arg("init")
            .output()
            .unwrap();
        storage
            .upsert_workspace(
                &Workspace::new(
                    project_id.clone(),
                    workspace.display().to_string(),
                    Utc::now(),
                ),
                &Actor::operator_a(),
            )
            .unwrap();

        let plan = prepare_launch(&storage, &project_id, directory.path()).unwrap();
        assert!(plan.config_path.exists());
        let config: Value =
            serde_json::from_str(&std::fs::read_to_string(&plan.config_path).unwrap()).unwrap();
        assert_eq!(config["mcp"]["servers"]["poc"]["type"], "local");
        let command = config["mcp"]["servers"]["poc"]["command"]
            .as_array()
            .unwrap()
            .iter()
            .map(|part| part.as_str().unwrap().to_string())
            .collect::<Vec<_>>();
        assert!(command.contains(&"proj-1".to_string()));
        assert!(command.contains(&"mcp".to_string()));
        assert!(plan.command.contains("opencode"));

        let exclude =
            std::fs::read_to_string(workspace.join(".git").join("info").join("exclude")).unwrap();
        assert!(exclude.lines().any(|line| line.trim() == ".opencode/"));

        // Existing servers are preserved on a second run.
        let mut existing = config.clone();
        existing["mcp"]["servers"]["other"] =
            json!({ "type": "remote", "url": "https://example.test/mcp" });
        std::fs::write(
            &plan.config_path,
            serde_json::to_vec_pretty(&existing).unwrap(),
        )
        .unwrap();
        prepare_launch(&storage, &project_id, directory.path()).unwrap();
        let merged: Value =
            serde_json::from_str(&std::fs::read_to_string(&plan.config_path).unwrap()).unwrap();
        assert!(merged["mcp"]["servers"]["other"].is_object());
        assert!(merged["mcp"]["servers"]["poc"].is_object());
    }

    #[test]
    fn launch_requires_a_workspace() {
        let (directory, storage, project_id) = setup();
        let error = prepare_launch(&storage, &project_id, directory.path()).unwrap_err();
        assert!(error.contains("workspace"));
    }
}
