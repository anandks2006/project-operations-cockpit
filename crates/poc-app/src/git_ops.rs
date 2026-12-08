use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, CurrentOperator};
use axum::extract::{Path, State};
use axum::{Extension, Json};
use chrono::Utc;
use poc_adapters::error::GitError;
use poc_adapters::git::{CliGitEngine, ConfirmedOperation, GitEngine, GitIdentity};
use poc_adapters::workspace::{assert_project_isolation, WorkspaceBinding};
use poc_core::activity::ActivityEvent;
use poc_core::actors::Actor;
use poc_core::domain::{Project, Workspace, WorkspaceState};
use poc_core::ids::ProjectId;
use poc_core::permissions::ProjectCapability;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path as FsPath;
use std::sync::Arc;

impl From<GitError> for ApiError {
    fn from(error: GitError) -> Self {
        use poc_adapters::error::GitError;
        let status = match &error {
            GitError::BranchMissing(_) => axum::http::StatusCode::NOT_FOUND,
            GitError::Io(_) => axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            GitError::ConfirmationRequired => axum::http::StatusCode::BAD_REQUEST,
            _ => axum::http::StatusCode::CONFLICT,
        };
        ApiError::new(status, error.to_string())
    }
}

fn engine() -> CliGitEngine {
    CliGitEngine::new()
}

fn project_and_workspace(state: &AppState, id: &str) -> ApiResult<(Project, Workspace)> {
    let project_id = ProjectId::new(id)?;
    let project = state
        .storage
        .get_project(&project_id)?
        .ok_or_else(|| ApiError::not_found(format!("project {project_id} not found")))?;
    let workspace = state.storage.get_workspace(&project_id)?.ok_or_else(|| {
        ApiError::conflict("No workspace is configured for this project".to_string())
    })?;
    let mut bindings = Vec::new();
    for stored in state.storage.list_workspaces()? {
        bindings.push(WorkspaceBinding::new(
            stored.project_id,
            stored.local_path.as_str(),
        ));
    }
    assert_project_isolation(&bindings, &project_id, FsPath::new(&workspace.local_path))
        .map_err(|error| ApiError::bad_request(error.to_string()))?;
    Ok((project, workspace))
}

fn record_git_activity(
    state: &AppState,
    actor: &Actor,
    project_id: &ProjectId,
    operation: &str,
    summary: String,
) -> ApiResult<()> {
    let activity = ActivityEvent::new(
        actor.clone(),
        "git",
        project_id.as_str(),
        operation,
        summary,
        Utc::now(),
    )
    .for_project(project_id.clone());
    state.storage.record_activity_event(&activity)?;
    Ok(())
}

fn status_snapshot(state: &AppState, project_id: &ProjectId) -> ApiResult<Value> {
    let (_, workspace) = project_and_workspace(state, project_id.as_str())?;
    let path = FsPath::new(&workspace.local_path);
    match engine().status(path) {
        Ok(repo) => Ok(json!({ "workspace": workspace, "repo": repo, "error": null })),
        Err(error) => {
            Ok(json!({ "workspace": workspace, "repo": null, "error": error.to_string() }))
        }
    }
}

pub async fn git_status(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let project_id = ProjectId::new(id)?;
    Ok(Json(status_snapshot(&state, &project_id)?))
}

pub async fn git_branches(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (_, workspace) = project_and_workspace(&state, &id)?;
    let branches = engine().branches(FsPath::new(&workspace.local_path))?;
    Ok(Json(json!(branches)))
}

pub async fn git_diff(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (_, workspace) = project_and_workspace(&state, &id)?;
    let path = FsPath::new(&workspace.local_path);
    let stat = engine().diff_stat(path)?;
    let log = engine().log_oneline(path, 10)?;
    Ok(Json(json!({ "stat": stat, "log": log })))
}

/// Restores safe workspace context: validates the directory, records dirty or
/// missing state instead of overwriting work, and switches back to the saved
/// branch only when the tree is clean.
pub async fn restore_workspace(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (project, mut workspace) = project_and_workspace(&state, &id)?;
    crate::api::require_project_capability(&state, &actor, &project.id, ProjectCapability::Edit)?;
    let path = FsPath::new(&workspace.local_path);
    if !path.is_dir() {
        workspace.state = WorkspaceState::Missing;
        workspace.updated_at = Utc::now();
        state.storage.upsert_workspace(&workspace, &actor)?;
        return Err(ApiError::bad_request(format!(
            "Workspace directory is missing: {}",
            workspace.local_path
        )));
    }
    let engine = engine();
    let repo = engine.status(path)?;
    if repo.dirty {
        workspace.state = WorkspaceState::Dirty;
        workspace.active_branch = repo.branch.clone();
        workspace.updated_at = Utc::now();
        state.storage.upsert_workspace(&workspace, &actor)?;
        return Err(ApiError::conflict(
            "Working tree has uncommitted changes; refusing to switch branches. Commit or stash them first.",
        ));
    }
    if let Some(saved_branch) = workspace.active_branch.clone() {
        if repo.branch.as_deref() != Some(saved_branch.as_str()) {
            engine.checkout(path, &saved_branch)?;
        }
    }
    let refreshed = engine.status(path)?;
    workspace.state = WorkspaceState::Healthy;
    workspace.active_branch = refreshed.branch.clone();
    workspace.last_opened_at = Some(Utc::now());
    workspace.updated_at = Utc::now();
    state.storage.upsert_workspace(&workspace, &actor)?;
    record_git_activity(
        &state,
        &actor,
        &project.id,
        "workspace_restored",
        format!(
            "Workspace restored on branch {}",
            workspace.active_branch.as_deref().unwrap_or("(detached)")
        ),
    )?;
    Ok(Json(json!({ "workspace": workspace, "repo": refreshed })))
}

#[derive(Deserialize)]
pub struct CheckoutRequest {
    branch: String,
}

pub async fn git_checkout(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
    Json(body): Json<CheckoutRequest>,
) -> ApiResult<Json<Value>> {
    let (project, mut workspace) = project_and_workspace(&state, &id)?;
    crate::api::require_project_capability(&state, &actor, &project.id, ProjectCapability::Edit)?;
    engine().checkout(FsPath::new(&workspace.local_path), &body.branch)?;
    workspace.active_branch = Some(body.branch.clone());
    workspace.updated_at = Utc::now();
    state.storage.upsert_workspace(&workspace, &actor)?;
    record_git_activity(
        &state,
        &actor,
        &project.id,
        "checkout",
        format!("Switched to branch {}", body.branch),
    )?;
    Ok(Json(status_snapshot(&state, &project.id)?))
}

#[derive(Deserialize)]
pub struct CreateBranchRequest {
    name: String,
}

pub async fn git_create_branch(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
    Json(body): Json<CreateBranchRequest>,
) -> ApiResult<Json<Value>> {
    let (project, mut workspace) = project_and_workspace(&state, &id)?;
    crate::api::require_project_capability(&state, &actor, &project.id, ProjectCapability::Edit)?;
    engine().create_branch(FsPath::new(&workspace.local_path), &body.name)?;
    workspace.active_branch = Some(body.name.clone());
    workspace.updated_at = Utc::now();
    state.storage.upsert_workspace(&workspace, &actor)?;
    record_git_activity(
        &state,
        &actor,
        &project.id,
        "create_branch",
        format!("Created branch {}", body.name),
    )?;
    Ok(Json(status_snapshot(&state, &project.id)?))
}

pub async fn git_stage(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (project, workspace) = project_and_workspace(&state, &id)?;
    crate::api::require_project_capability(&state, &actor, &project.id, ProjectCapability::Edit)?;
    engine().stage_all(FsPath::new(&workspace.local_path))?;
    record_git_activity(
        &state,
        &actor,
        &project.id,
        "stage",
        "Staged all changes".to_string(),
    )?;
    Ok(Json(status_snapshot(&state, &project.id)?))
}

#[derive(Deserialize)]
pub struct CommitRequest {
    message: String,
}

pub async fn git_commit(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
    Json(body): Json<CommitRequest>,
) -> ApiResult<Json<Value>> {
    let (project, workspace) = project_and_workspace(&state, &id)?;
    crate::api::require_project_capability(&state, &actor, &project.id, ProjectCapability::Edit)?;
    let (Some(name), Some(email)) = (&workspace.git_identity_name, &workspace.git_identity_email)
    else {
        return Err(ApiError::bad_request(
            "Configure the workspace Git author name and email before committing",
        ));
    };
    let identity = GitIdentity {
        name: name.clone(),
        email: email.clone(),
    };
    let outcome = engine().commit(FsPath::new(&workspace.local_path), &body.message, &identity)?;
    record_git_activity(
        &state,
        &actor,
        &project.id,
        "commit",
        format!(
            "Committed {} on {}",
            outcome.sha,
            outcome.branch.as_deref().unwrap_or("HEAD")
        ),
    )?;
    Ok(Json(
        json!({ "commit": outcome, "status": status_snapshot(&state, &project.id)? }),
    ))
}

pub async fn git_push(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (project, workspace) = project_and_workspace(&state, &id)?;
    crate::api::require_project_capability(&state, &actor, &project.id, ProjectCapability::Edit)?;
    let remote_url = workspace.remote.clone().ok_or_else(|| {
        ApiError::bad_request("Configure the workspace remote URL before pushing")
    })?;
    engine().push(FsPath::new(&workspace.local_path), "origin", &remote_url)?;
    record_git_activity(
        &state,
        &actor,
        &project.id,
        "push",
        format!("Pushed to {remote_url}"),
    )?;
    Ok(Json(json!({ "pushed": true, "remote": remote_url })))
}

#[derive(Deserialize)]
pub struct DestructiveRequest {
    target: Option<String>,
    reason: String,
    confirm: bool,
}

pub async fn git_reset(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
    Json(body): Json<DestructiveRequest>,
) -> ApiResult<Json<Value>> {
    if !body.confirm {
        return Err(ApiError::bad_request(
            "Destructive operations require explicit confirmation",
        ));
    }
    let (project, workspace) = project_and_workspace(&state, &id)?;
    crate::api::require_project_capability(&state, &actor, &project.id, ProjectCapability::Admin)?;
    let confirmation = ConfirmedOperation::new(actor.id.clone(), body.reason)?;
    let target = body.target.unwrap_or_else(|| "HEAD".to_string());
    engine().reset_hard(FsPath::new(&workspace.local_path), &target, &confirmation)?;
    record_git_activity(
        &state,
        &actor,
        &project.id,
        "reset_hard",
        format!(
            "Hard reset to {target} (confirmed: {})",
            confirmation.reason
        ),
    )?;
    Ok(Json(json!({ "reset": target })))
}

pub async fn git_force_push(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
    Json(body): Json<DestructiveRequest>,
) -> ApiResult<Json<Value>> {
    if !body.confirm {
        return Err(ApiError::bad_request(
            "Destructive operations require explicit confirmation",
        ));
    }
    let (project, workspace) = project_and_workspace(&state, &id)?;
    crate::api::require_project_capability(&state, &actor, &project.id, ProjectCapability::Admin)?;
    let remote_url = workspace.remote.clone().ok_or_else(|| {
        ApiError::bad_request("Configure the workspace remote URL before pushing")
    })?;
    let confirmation = ConfirmedOperation::new(actor.id.clone(), body.reason)?;
    engine().force_push(
        FsPath::new(&workspace.local_path),
        "origin",
        &remote_url,
        &confirmation,
    )?;
    record_git_activity(
        &state,
        &actor,
        &project.id,
        "force_push",
        format!(
            "Force-pushed to {remote_url} (confirmed: {})",
            confirmation.reason
        ),
    )?;
    Ok(Json(json!({ "force_pushed": true })))
}
