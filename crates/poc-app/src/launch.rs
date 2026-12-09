//! Per-project agent launcher.
//!
//! Writes a workspace-local OpenCode MCP config pointing at this project (and
//! excludes it from Git via `.git/info/exclude`), then can start OpenCode in
//! the workspace so its file tools and the MCP session share one directory.

use poc_core::ids::ProjectId;
use poc_storage::Storage;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const MCP_TOOLS: &str = "project_context,list_requirements,get_requirement,list_actions,get_activity,project_workspace,list_github_identities,github_repository_overview,switch_github_identity,list_checks,git_status,git_diff,list_milestones,list_repositories,search_records,project_report,list_terminal_sessions,run_checks,create_action_item,add_handoff_note,queue_github_refresh,create_student_repository";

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

/// Resolves a student selector to an active project without guessing between
/// students or choosing a project on the operator's behalf.
pub fn project_for_student(
    storage: &Storage,
    selector: &str,
    requested_project: Option<&ProjectId>,
) -> Result<ProjectId, String> {
    let selector = selector.trim();
    if selector.is_empty() {
        return Err("Enter a student ID or name".into());
    }
    let students = storage
        .list_students(false)
        .map_err(|error| error.to_string())?;
    let student = if let Some(student) = students
        .iter()
        .find(|student| student.id.as_str() == selector)
    {
        student
    } else {
        let name = selector.to_lowercase();
        let matches: Vec<_> = students
            .iter()
            .filter(|student| student.display_name.to_lowercase() == name)
            .collect();
        match matches.as_slice() {
            [] => return Err(format!("No active student matches {selector:?}")),
            [student] => *student,
            _ => {
                return Err(format!(
                    "Several students match {selector:?}; use a student ID: {}",
                    matches
                        .iter()
                        .map(|student| student.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            }
        }
    };
    let projects: Vec<_> = storage
        .list_projects(false)
        .map_err(|error| error.to_string())?
        .into_iter()
        .filter(|project| project.student_ids.contains(&student.id))
        .collect();
    if let Some(requested) = requested_project {
        return projects
            .into_iter()
            .find(|project| &project.id == requested)
            .map(|project| project.id)
            .ok_or_else(|| {
                format!(
                    "Project {requested} is not linked to student {}",
                    student.id
                )
            });
    }
    match projects.as_slice() {
        [] => Err(format!("Student {} has no active projects", student.id)),
        [project] => Ok(project.id.clone()),
        _ => Err(format!(
            "Select a project with --project: {}",
            projects
                .iter()
                .map(|project| format!("{} ({})", project.name, project.id))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn project_workspace(storage: &Storage, project_id: &ProjectId) -> Result<PathBuf, String> {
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

    let bindings = storage
        .list_workspaces()
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|workspace| {
            poc_adapters::workspace::WorkspaceBinding::new(
                workspace.project_id,
                workspace.local_path,
            )
        })
        .collect::<Vec<_>>();
    poc_adapters::workspace::assert_project_isolation(&bindings, project_id, &workspace_path)
        .map_err(|error| error.to_string())?;

    let workspace_path = workspace_path
        .canonicalize()
        .map_err(|error| error.to_string())?;
    Ok(workspace_path)
}

#[derive(Debug, serde::Serialize)]
pub struct ClientLaunch {
    pub project_id: ProjectId,
    pub workspace: PathBuf,
    pub agent: String,
    pub mcp_config: String,
    pub mcp_command: Vec<String>,
    pub command: Vec<String>,
}

impl ClientLaunch {
    pub fn start(&self) -> Result<(), String> {
        let (program, args) = self.command.split_first().ok_or_else(|| {
            "Specify the client's executable and arguments after --, or use --no-start".to_string()
        })?;
        let mut command = std::process::Command::new(program);
        command
            .args(args)
            .current_dir(&self.workspace)
            .env("RIVET_PROJECT_ID", self.project_id.as_str())
            .env("RIVET_WORKSPACE", &self.workspace)
            .env("RIVET_MCP_CONFIG", &self.mcp_config)
            .env(
                "RIVET_MCP_COMMAND",
                serde_json::to_string(&self.mcp_command).map_err(|e| e.to_string())?,
            );
        if self.agent == "opencode" {
            command.env("OPENCODE_CONFIG_CONTENT", &self.mcp_config);
        }
        let status = command
            .status()
            .map_err(|error| format!("could not start {program}: {error}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{program} exited with {status}"))
        }
    }
}

pub fn prepare_client(
    storage: &Storage,
    project_id: &ProjectId,
    data_dir: &Path,
    agent: &str,
    custom: &[String],
) -> Result<ClientLaunch, String> {
    let workspace = project_workspace(storage, project_id)?;
    let data_dir = data_dir.canonicalize().map_err(|error| error.to_string())?;
    let agent = agent.trim().to_ascii_lowercase();
    if agent.is_empty() {
        return Err("Provide a coding agent name".into());
    }
    let mcp_config = crate::mcp_config::render(&agent, project_id, &data_dir)?;
    let mcp_command = crate::mcp_config::command_parts(project_id, &data_dir, &agent)?;
    let mut command = if custom.is_empty() {
        match agent.as_str() {
            "codex" | "claude" | "opencode" => vec![agent.clone()],
            _ => Vec::new(),
        }
    } else {
        custom.to_vec()
    };
    if custom.is_empty() && !command.is_empty() {
        match agent.as_str() {
            "claude" => {
                command.splice(1..1, ["--mcp-config".to_owned(), mcp_config.clone()]);
            }
            "codex" => {
                let args = mcp_command[1..]
                    .iter()
                    .map(|arg| crate::mcp_config::toml_string(arg))
                    .collect::<Vec<_>>()
                    .join(", ");
                command.splice(
                    1..1,
                    [
                        "-c".to_owned(),
                        format!(
                            "mcp_servers.poc.command={}",
                            crate::mcp_config::toml_string(&mcp_command[0])
                        ),
                        "-c".to_owned(),
                        format!("mcp_servers.poc.args=[{args}]"),
                    ],
                );
            }
            _ => {}
        }
    }
    Ok(ClientLaunch {
        project_id: project_id.clone(),
        workspace,
        agent,
        mcp_config,
        mcp_command,
        command,
    })
}

/// Prepares the legacy workspace-local OpenCode configuration.
pub fn prepare_launch(
    storage: &Storage,
    project_id: &ProjectId,
    data_dir: &Path,
) -> Result<LaunchPlan, String> {
    let workspace_path = project_workspace(storage, project_id)?;
    let data_dir = data_dir.canonicalize().map_err(|error| error.to_string())?;
    let mcp_server = mcp_server_config(project_id, &data_dir, &workspace_path)?;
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
    fn student_selection_requires_an_explicit_choice_when_ambiguous() {
        use poc_core::{domain::Student, ids::StudentId};

        let (_directory, storage, project_id) = setup();
        let actor = Actor::operator_a();
        let student = Student::new(StudentId::new("student-1").unwrap(), "Asha Rao", Utc::now());
        storage.upsert_student(&student, &actor).unwrap();
        let mut project = storage.get_project(&project_id).unwrap().unwrap();
        project.student_ids.push(student.id.clone());
        storage.upsert_project(&project, &actor).unwrap();
        assert_eq!(
            project_for_student(&storage, "ASHA RAO", None).unwrap(),
            project_id
        );
        assert_eq!(
            project_for_student(&storage, "student-1", None).unwrap(),
            project_id
        );

        let other_id = ProjectId::new("proj-2").unwrap();
        let mut other = Project::new(other_id.clone(), "Other project", Utc::now());
        other.student_ids.push(student.id.clone());
        storage.upsert_project(&other, &actor).unwrap();
        let error = project_for_student(&storage, "student-1", None).unwrap_err();
        assert!(error.contains("proj-1") && error.contains("proj-2"));
        assert_eq!(
            project_for_student(&storage, "student-1", Some(&other_id)).unwrap(),
            other_id
        );

        let namesake = Student::new(StudentId::new("student-2").unwrap(), "Asha Rao", Utc::now());
        storage.upsert_student(&namesake, &actor).unwrap();
        let error = project_for_student(&storage, "Asha Rao", None).unwrap_err();
        assert!(error.contains("student-1") && error.contains("student-2"));
        assert!(project_for_student(&storage, "student-2", Some(&other_id)).is_err());
    }

    #[test]
    fn client_plans_share_workspace_and_project_without_writing_into_it() {
        let (directory, storage, project_id) = setup();
        let workspace = directory.path().join("workspace with spaces");
        std::fs::create_dir(&workspace).unwrap();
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

        for agent in [
            "claude",
            "codex",
            "opencode",
            "cursor",
            "antigravity",
            "generic",
        ] {
            let custom = [
                "agent-wrapper".to_owned(),
                "--data-dir".into(),
                "client data".into(),
            ];
            let plan =
                prepare_client(&storage, &project_id, directory.path(), agent, &custom).unwrap();
            assert_eq!(plan.workspace, workspace.canonicalize().unwrap());
            assert_eq!(plan.project_id, project_id);
            assert_eq!(plan.command.first().unwrap(), "agent-wrapper");
            assert_eq!(plan.command, custom);
            let direct =
                prepare_client(&storage, &project_id, directory.path(), agent, &[]).unwrap();
            match agent {
                "claude" => assert_eq!(direct.command[1], "--mcp-config"),
                "codex" => assert_eq!(direct.command[1], "-c"),
                "opencode" => assert_eq!(direct.command, ["opencode"]),
                _ => assert!(direct.command.is_empty()),
            }
            assert!(plan
                .mcp_command
                .windows(2)
                .any(|pair| pair == ["--project", "proj-1"]));
            assert!(plan.mcp_config.contains("proj-1"));
            assert_eq!(std::fs::read_dir(&workspace).unwrap().count(), 0);
        }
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
