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
    let (project, workspace) = project_and_workspace(state, project_id.as_str())?;
    let path = FsPath::new(&workspace.local_path);
    let can_clone = !project.student_ids.is_empty()
        && path.is_absolute()
        && matches!(std::fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        && workspace
            .remote
            .as_deref()
            .is_some_and(|remote| matches!(github_remote(remote), Ok(Some(_))));
    match engine().status(path) {
        Ok(repo) => Ok(json!({ "workspace": workspace, "repo": repo, "error": null })),
        Err(error) => Ok(
            json!({ "workspace": workspace, "repo": null, "can_clone": can_clone, "error": error.to_string() }),
        ),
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

fn github_remote(remote: &str) -> ApiResult<Option<(String, String)>> {
    let path = if let Some(path) = remote.strip_prefix("git@github.com:") {
        path.to_owned()
    } else if let Ok(url) = reqwest::Url::parse(remote) {
        if url.host_str() != Some("github.com") {
            return Ok(None);
        }
        if !matches!(url.scheme(), "https" | "ssh")
            || url.port().is_some()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !(url.username().is_empty() || (url.scheme() == "ssh" && url.username() == "git"))
        {
            return Err(ApiError::bad_request("Use a canonical GitHub remote URL"));
        }
        url.path().trim_start_matches('/').to_owned()
    } else {
        return Ok(None);
    };
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path
        .split_once('/')
        .filter(|(owner, repo)| !owner.is_empty() && !repo.is_empty() && !repo.contains('/'))
        .ok_or_else(|| ApiError::bad_request("Use a GitHub owner/repository remote"))?;
    Ok(Some((owner.to_owned(), repo.to_owned())))
}

#[derive(Clone, Copy)]
enum RemoteGitOperation {
    Clone,
    Push { force: bool },
    Fetch { pull: bool },
}

async fn student_remote_operation(
    state: &AppState,
    actor: &Actor,
    project: &Project,
    workspace: &Workspace,
    remote: &str,
    operation: RemoteGitOperation,
) -> ApiResult<bool> {
    use crate::broker_client::BrokerClient;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use poc_adapters::secrets::Secret;

    if project.student_ids.is_empty() {
        return Ok(false);
    }
    let Some((owner, name)) = github_remote(remote)? else {
        return Ok(false);
    };
    let repository = state
        .storage
        .list_repositories(&project.id)?
        .into_iter()
        .find(|link| {
            !link.archived
                && link.provider == "github"
                && link.owner.eq_ignore_ascii_case(&owner)
                && link.name.eq_ignore_ascii_case(&name)
        })
        .ok_or_else(|| {
            ApiError::conflict(
                "Link the workspace GitHub repository to this project before using remote Git operations",
            )
        })?;
    let (student, account) =
        crate::github_connection::verified_student_owner(state, project, &owner)?;
    let client =
        BrokerClient::from_config(&state.storage, state.credential_store.as_ref(), &actor.id)
            .map_err(crate::broker_api::broker_error)?;
    let repository = format!("{}/{}", repository.owner, repository.name);
    let url = client
        .git_url(&repository)
        .map_err(crate::broker_api::broker_error)?;
    let lease = client
        .create_git_lease(
            student.as_str(),
            project.id.as_str(),
            &repository,
            "",
            &account,
            matches!(operation, RemoteGitOperation::Push { .. }),
        )
        .await
        .map_err(crate::broker_api::broker_error)?;
    let header = Secret::new(format!(
        "Authorization: Basic {}",
        STANDARD.encode(format!("rivet:{}", lease.expose()))
    ));
    let path = workspace.local_path.clone();
    let identity = workspace
        .git_identity_name
        .clone()
        .zip(workspace.git_identity_email.clone())
        .map(|(name, email)| GitIdentity { name, email });
    let remote = remote.to_owned();
    tokio::task::spawn_blocking(move || {
        let engine = engine();
        let path = FsPath::new(&path);
        match operation {
            RemoteGitOperation::Clone => {
                engine.clone_through_broker(path, &remote, url.as_str(), &header, identity.as_ref())
            }
            RemoteGitOperation::Push { force } => {
                engine.push_through_broker(path, &remote, url.as_str(), &header, force)
            }
            RemoteGitOperation::Fetch { pull } => {
                engine.fetch_through_broker(path, &remote, url.as_str(), &header, pull)
            }
        }
    })
    .await
    .map_err(|_| ApiError::internal("Git task could not complete"))??;
    Ok(true)
}

pub async fn git_clone(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (project, workspace) = project_and_workspace(&state, &id)?;
    crate::api::require_project_capability(&state, &actor, &project.id, ProjectCapability::Edit)?;
    let remote = workspace
        .remote
        .as_deref()
        .ok_or_else(|| ApiError::bad_request("Configure the workspace GitHub remote first"))?;
    if !student_remote_operation(
        &state,
        &actor,
        &project,
        &workspace,
        remote,
        RemoteGitOperation::Clone,
    )
    .await?
    {
        return Err(ApiError::bad_request(
            "Cockpit clone requires a linked student GitHub repository",
        ));
    }
    record_git_activity(
        &state,
        &actor,
        &project.id,
        "clone",
        "Cloned the linked repository".into(),
    )?;
    Ok(Json(json!({"completed": "clone"})))
}

async fn fetch_or_pull(
    state: Arc<AppState>,
    actor: Actor,
    id: String,
    pull: bool,
) -> ApiResult<Json<Value>> {
    let (project, workspace) = project_and_workspace(&state, &id)?;
    crate::api::require_project_capability(&state, &actor, &project.id, ProjectCapability::Edit)?;
    let remote = workspace
        .remote
        .as_deref()
        .ok_or_else(|| ApiError::bad_request("Configure the workspace remote URL first"))?;
    if !student_remote_operation(
        &state,
        &actor,
        &project,
        &workspace,
        remote,
        RemoteGitOperation::Fetch { pull },
    )
    .await?
    {
        let path = workspace.local_path.clone();
        let remote = remote.to_owned();
        tokio::task::spawn_blocking(move || {
            let engine = engine();
            let path = FsPath::new(&path);
            engine.verify_fetch_remote(path, &remote)?;
            if pull {
                engine.pull(path, "origin")
            } else {
                engine.fetch(path, "origin")
            }
        })
        .await
        .map_err(|_| ApiError::internal("Git task could not complete"))??;
    }
    let action = if pull { "pull" } else { "fetch" };
    record_git_activity(
        &state,
        &actor,
        &project.id,
        action,
        format!("Git {action} completed"),
    )?;
    Ok(Json(json!({"completed": action})))
}

pub async fn git_fetch(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    fetch_or_pull(state, actor, id, false).await
}

pub async fn git_pull(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    fetch_or_pull(state, actor, id, true).await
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
    if !student_remote_operation(
        &state,
        &actor,
        &project,
        &workspace,
        &remote_url,
        RemoteGitOperation::Push { force: false },
    )
    .await?
    {
        engine().push(FsPath::new(&workspace.local_path), "origin", &remote_url)?;
    }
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
    if !student_remote_operation(
        &state,
        &actor,
        &project,
        &workspace,
        &remote_url,
        RemoteGitOperation::Push { force: true },
    )
    .await?
    {
        engine().force_push(
            FsPath::new(&workspace.local_path),
            "origin",
            &remote_url,
            &confirmation,
        )?;
    }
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
