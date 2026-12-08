//! Opening a project workspace in an external editor or file manager.
//!
//! The executable is chosen by the server configuration, never by the request:
//! the API only accepts an enum target. The path always comes from the
//! project's stored workspace after isolation checks.

use crate::api::project_or_404;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, CurrentOperator};
use axum::extract::{Path, State};
use axum::{Extension, Json};
use chrono::Utc;
use poc_adapters::workspace::{assert_project_isolation, WorkspaceBinding};
use poc_core::activity::ActivityEvent;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenTarget {
    Editor,
    FileManager,
}

#[derive(Debug, Error)]
pub enum OpenError {
    #[error("no editor is configured; set POC_EDITOR (for example `code` or `notepad`)")]
    EditorNotConfigured,
    #[error("could not launch {program}: {message}")]
    Launch { program: String, message: String },
}

pub trait ExternalOpener: Send + Sync {
    fn open(
        &self,
        target: OpenTarget,
        path: &FsPath,
        editor_command: Option<&str>,
    ) -> Result<(), OpenError>;
}

/// Launches the configured editor or the platform file manager.
pub struct SystemOpener;

fn split_command(command: &str) -> Option<(&str, Vec<&str>)> {
    let mut parts = command.split_whitespace();
    let program = parts.next()?;
    Some((program, parts.collect()))
}

impl ExternalOpener for SystemOpener {
    fn open(
        &self,
        target: OpenTarget,
        path: &FsPath,
        editor_command: Option<&str>,
    ) -> Result<(), OpenError> {
        match target {
            OpenTarget::Editor => {
                let command = editor_command.ok_or(OpenError::EditorNotConfigured)?;
                let (program, args) =
                    split_command(command).ok_or(OpenError::EditorNotConfigured)?;
                std::process::Command::new(program)
                    .args(args)
                    .arg(path)
                    .spawn()
                    .map_err(|error| OpenError::Launch {
                        program: program.to_string(),
                        message: error.to_string(),
                    })?;
            }
            OpenTarget::FileManager => {
                let (program, args) = file_manager_command(path);
                std::process::Command::new(&program)
                    .args(args)
                    .spawn()
                    .map_err(|error| OpenError::Launch {
                        program: program.clone(),
                        message: error.to_string(),
                    })?;
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn file_manager_command(path: &FsPath) -> (String, Vec<String>) {
    ("explorer.exe".to_string(), vec![path.display().to_string()])
}

#[cfg(target_os = "macos")]
fn file_manager_command(path: &FsPath) -> (String, Vec<String>) {
    ("open".to_string(), vec![path.display().to_string()])
}

#[cfg(all(unix, not(target_os = "macos")))]
fn file_manager_command(path: &FsPath) -> (String, Vec<String>) {
    ("xdg-open".to_string(), vec![path.display().to_string()])
}

#[derive(Deserialize)]
pub struct OpenRequest {
    pub target: OpenTarget,
}

pub async fn open_workspace(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
    Json(body): Json<OpenRequest>,
) -> ApiResult<Json<Value>> {
    let project = project_or_404(&state.storage, &id)?;
    let workspace = state
        .storage
        .get_workspace(&project.id)?
        .ok_or_else(|| ApiError::conflict("Configure a project workspace first"))?;
    let path = PathBuf::from(&workspace.local_path);
    if !path.exists() {
        return Err(ApiError::bad_request(format!(
            "Workspace path does not exist: {}",
            path.display()
        )));
    }
    let mut bindings = Vec::new();
    for stored in state.storage.list_workspaces()? {
        bindings.push(WorkspaceBinding::new(
            stored.project_id,
            stored.local_path.as_str(),
        ));
    }
    assert_project_isolation(&bindings, &project.id, &path)
        .map_err(|error| ApiError::bad_request(error.to_string()))?;

    state
        .opener
        .open(
            body.target,
            &path,
            crate::settings_service::get_plain(
                &state.storage,
                crate::settings_service::EDITOR_COMMAND,
            )?
            .or_else(|| std::env::var("POC_EDITOR").ok())
            .as_deref(),
        )
        .map_err(|error| ApiError::bad_request(error.to_string()))?;

    let activity = ActivityEvent::new(
        actor,
        "workspace",
        project.id.as_str(),
        "opened_externally",
        format!(
            "Workspace opened in {}: {}",
            match body.target {
                OpenTarget::Editor => "editor",
                OpenTarget::FileManager => "file manager",
            },
            path.display()
        ),
        Utc::now(),
    )
    .for_project(project.id.clone());
    state.storage.record_activity_event(&activity)?;

    Ok(Json(json!({
        "opened": body.target,
        "path": workspace.local_path,
    })))
}
