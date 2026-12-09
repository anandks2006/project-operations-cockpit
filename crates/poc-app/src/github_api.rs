use crate::error::{ApiError, ApiResult};
use crate::github_worker::REPOSITORY_REFRESH;
use crate::state::{AppState, CurrentOperator, PendingDeviceCode};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::Utc;
use poc_adapters::github::GithubClient;
use poc_adapters::{GithubError, PollOutcome};
use poc_core::activity::ActivityEvent;
use poc_core::domain::{Project, RepositoryLink};
use poc_core::ids::ProjectId;
use poc_core::permissions::ProjectCapability;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

impl From<GithubError> for ApiError {
    fn from(error: GithubError) -> Self {
        use poc_adapters::GithubError;
        let status = match &error {
            GithubError::Authentication { .. } => StatusCode::UNAUTHORIZED,
            GithubError::Authorization { .. } => StatusCode::FORBIDDEN,
            GithubError::PrimaryRateLimit { .. } | GithubError::SecondaryRateLimit { .. } => {
                StatusCode::TOO_MANY_REQUESTS
            }
            GithubError::NotFound { .. } => StatusCode::NOT_FOUND,
            GithubError::Network { .. } | GithubError::Service { .. } => StatusCode::BAD_GATEWAY,
            GithubError::Other { status, .. } => {
                StatusCode::from_u16(*status).unwrap_or(StatusCode::BAD_GATEWAY)
            }
        };
        ApiError::new(status, error.to_string())
    }
}

async fn context(
    state: &AppState,
    actor: &poc_core::actors::Actor,
    id: &str,
) -> ApiResult<(Project, RepositoryLink, Arc<dyn GithubClient>)> {
    let project_id = ProjectId::new(id)?;
    let project = state
        .storage
        .get_project(&project_id)?
        .ok_or_else(|| ApiError::not_found(format!("project {project_id} not found")))?;
    let repository = state
        .storage
        .list_repositories(&project.id)?
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::bad_request("Link a GitHub repository to this project first"))?;
    crate::api::require_project_capability(state, actor, &project.id, ProjectCapability::View)?;
    if let Some(client) =
        crate::github_connection::brokered_repository_client(state, actor, &project, &repository)
            .await?
    {
        return Ok((project, repository, client));
    }
    // Pinned identity wins; otherwise the active identity. Never silently
    // substitute a different account for a pinned one.
    let client = match repository.identity_ref.as_deref() {
        Some(identity_id) => state.github_for_identity(identity_id).ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                format!(
                    "The GitHub identity `{identity_id}` pinned to this repository is not connected. \
                     Store its token in Settings."
                ),
            )
        })?,
        None => state.active_github().ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "No GitHub identity is connected. Register an identity in Settings and store a token.",
            )
        })?,
    };
    Ok((project, repository, client))
}

fn cache_github(
    storage: &poc_storage::Storage,
    entity_type: &str,
    entity_id: &str,
    project_id: &ProjectId,
    title: &str,
    body: &str,
) {
    if let Err(error) = storage.cache_github_entity(entity_type, entity_id, project_id, title, body)
    {
        tracing::warn!(%error, "failed to cache GitHub entity for search");
    }
}

async fn read_github<T: Send + 'static>(
    read: impl FnOnce() -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|_| ApiError::internal("Repository read task failed"))?
}

pub async fn repository_overview(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (_, repository, client) = context(&state, &actor, &id).await?;
    read_github(move || {
        let info = client.repository(&repository.owner, &repository.name)?;
        let readme = client.readme(&repository.owner, &repository.name)?;
        let branches = client.branches(&repository.owner, &repository.name)?;
        let commits = client.commits(&repository.owner, &repository.name, 15)?;
        let check_runs = client.check_runs(&repository.owner, &repository.name)?;
        cache_github(
            &state.storage,
            "github_repository",
            &info.full_name,
            &repository.project_id,
            &info.full_name,
            info.description.as_deref().unwrap_or(""),
        );
        for branch in &branches {
            cache_github(
                &state.storage,
                "github_branch",
                &format!("{}#{}", info.full_name, branch.name),
                &repository.project_id,
                &branch.name,
                &branch.commit_sha,
            );
        }
        for commit in &commits {
            cache_github(
                &state.storage,
                "github_commit",
                &commit.sha,
                &repository.project_id,
                &commit.message,
                &commit.author,
            );
        }
        Ok(Json(json!({
            "repository": info,
            "readme": readme,
            "branches": branches,
            "commits": commits,
            "check_runs": check_runs,
            "identity_ref": repository.identity_ref,
            "fetched_at": Utc::now(),
        })))
    })
    .await
}

pub async fn pull_requests(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (_, repository, client) = context(&state, &actor, &id).await?;
    read_github(move || {
        let pulls = client.pull_requests(&repository.owner, &repository.name)?;
        for pull in &pulls {
            cache_github(
                &state.storage,
                "github_pull",
                &format!("{}#{}", repository.full_name(), pull.number),
                &repository.project_id,
                &pull.title,
                &format!(
                    "{} {} -> {}",
                    pull.author, pull.head_branch, pull.base_branch
                ),
            );
        }
        Ok(Json(
            json!({ "pull_requests": pulls, "fetched_at": Utc::now() }),
        ))
    })
    .await
}

pub async fn pull_request_detail(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path((id, number)): Path<(String, u64)>,
) -> ApiResult<Json<Value>> {
    let (_, repository, client) = context(&state, &actor, &id).await?;
    read_github(move || {
        let detail = client.pull_request(&repository.owner, &repository.name, number)?;
        let comments = client.pull_request_comments(&repository.owner, &repository.name, number)?;
        cache_github(
            &state.storage,
            "github_pull",
            &format!("{}#{}", repository.full_name(), detail.pull.number),
            &repository.project_id,
            &detail.pull.title,
            &format!(
                "{} {} {}",
                detail.body,
                detail.pull.author,
                comments
                    .iter()
                    .map(|comment| comment.body.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        );
        Ok(Json(json!({
            "detail": detail,
            "comments": comments,
            "fetched_at": Utc::now()
        })))
    })
    .await
}

pub async fn issues(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (_, repository, client) = context(&state, &actor, &id).await?;
    read_github(move || {
        let issues = client.issues(&repository.owner, &repository.name)?;
        for issue in &issues {
            cache_github(
                &state.storage,
                "github_issue",
                &format!("{}#{}", repository.full_name(), issue.number),
                &repository.project_id,
                &issue.title,
                &format!("{} {}", issue.author, issue.labels.join(" ")),
            );
        }
        Ok(Json(json!({ "issues": issues, "fetched_at": Utc::now() })))
    })
    .await
}

pub async fn commits(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let (_, repository, client) = context(&state, &actor, &id).await?;
    read_github(move || {
        let commits = client.commits(&repository.owner, &repository.name, 50)?;
        for commit in &commits {
            cache_github(
                &state.storage,
                "github_commit",
                &commit.sha,
                &repository.project_id,
                &commit.message,
                &commit.author,
            );
        }
        Ok(Json(
            json!({ "commits": commits, "fetched_at": Utc::now() }),
        ))
    })
    .await
}

pub async fn commit_detail(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path((id, sha)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let (_, repository, client) = context(&state, &actor, &id).await?;
    read_github(move || {
        let detail = client.commit(&repository.owner, &repository.name, &sha)?;
        Ok(Json(json!({ "detail": detail, "fetched_at": Utc::now() })))
    })
    .await
}

// ------------------------------------------------------ device authorization

/// Uses the injected flow in tests; otherwise builds the live device-flow
/// client from Settings (or environment) at request time, so pasting a client
/// ID in the UI takes effect without restarting the server.
fn device_flow(state: &AppState) -> ApiResult<Arc<dyn crate::github_connection::GithubDeviceFlow>> {
    if let Some(flow) = &state.device_flow {
        return Ok(flow.clone());
    }
    let client_id = crate::settings_service::github_client_id(&state.storage)
        .map_err(ApiError::internal)?
        .ok_or_else(|| {
            ApiError::bad_request(
                "Set the GitHub OAuth client ID in Settings (or POC_GITHUB_CLIENT_ID) first",
            )
        })?;
    let secret = crate::settings_service::github_client_secret(state.credential_store.as_ref())
        .map_err(ApiError::internal)?;
    let live = crate::github_connection::LiveDeviceFlow::new(client_id, secret)
        .map_err(ApiError::internal)?;
    Ok(Arc::new(live))
}

#[derive(Deserialize)]
pub struct DeviceStartRequest {
    pub credential_ref: String,
}

/// Starts GitHub OAuth device flow for an already-registered identity.
pub async fn device_start(
    State(state): State<Arc<AppState>>,
    Json(body): Json<DeviceStartRequest>,
) -> ApiResult<Json<Value>> {
    let flow = device_flow(&state)?;
    let identity_exists = state
        .storage
        .list_github_identities()?
        .iter()
        .any(|identity| identity.credential_ref == body.credential_ref);
    if !identity_exists {
        return Err(ApiError::bad_request(
            "Register identity metadata with this credential reference first",
        ));
    }
    let code = flow.request_code()?;
    let interval = code.interval.max(5);
    state.device_codes.lock().expect("device codes").insert(
        body.credential_ref.clone(),
        PendingDeviceCode {
            code: code.clone(),
            interval,
            started_at: Utc::now(),
        },
    );
    Ok(Json(json!({
        "credential_ref": body.credential_ref,
        "user_code": code.user_code,
        "verification_uri": code.verification_uri,
        "expires_in": code.expires_in,
        "interval": interval,
    })))
}

#[derive(Deserialize)]
pub struct DevicePollRequest {
    pub credential_ref: String,
}

pub async fn device_poll(
    State(state): State<Arc<AppState>>,
    Json(body): Json<DevicePollRequest>,
) -> ApiResult<Json<Value>> {
    let flow = device_flow(&state)?;
    let pending = state
        .device_codes
        .lock()
        .expect("device codes")
        .get(&body.credential_ref)
        .cloned()
        .ok_or_else(|| ApiError::bad_request("No GitHub authorization is in progress"))?;
    if Utc::now() > pending.started_at + chrono::Duration::seconds(pending.code.expires_in as i64) {
        state
            .device_codes
            .lock()
            .expect("device codes")
            .remove(&body.credential_ref);
        return Err(ApiError::bad_request(
            "Device code expired; start authorization again",
        ));
    }
    match flow.poll(&pending.code.device_code)? {
        PollOutcome::Authorized { token, scope } => {
            crate::github_connection::store_token(
                state.credential_store.as_ref(),
                &body.credential_ref,
                token.expose(),
            )
            .map_err(ApiError::internal)?;
            let identity = state
                .storage
                .list_github_identities()?
                .into_iter()
                .find(|identity| identity.credential_ref == body.credential_ref)
                .ok_or_else(|| ApiError::bad_request("Identity metadata disappeared"))?;
            let mut updated = identity;
            updated.status = "connected".to_string();
            updated.permissions = json!({ "scopes": scope });
            state.storage.upsert_github_identity(&updated)?;
            if let Ok(client) = poc_adapters::HttpGithubClient::new(token) {
                state.register_github_client(&updated.id, Arc::new(client));
            }
            state
                .device_codes
                .lock()
                .expect("device codes")
                .remove(&body.credential_ref);
            Ok(Json(json!({ "status": "authorized", "scopes": scope })))
        }
        PollOutcome::Pending => Ok(Json(json!({ "status": "pending" }))),
        PollOutcome::SlowDown => {
            let interval = {
                let mut codes = state.device_codes.lock().expect("device codes");
                match codes.get_mut(&body.credential_ref) {
                    Some(entry) => {
                        entry.interval += 5;
                        entry.interval
                    }
                    None => 10,
                }
            };
            Ok(Json(json!({ "status": "slow_down", "interval": interval })))
        }
        PollOutcome::Denied => {
            state
                .device_codes
                .lock()
                .expect("device codes")
                .remove(&body.credential_ref);
            Err(ApiError::bad_request("Authorization was denied"))
        }
        PollOutcome::Expired => {
            state
                .device_codes
                .lock()
                .expect("device codes")
                .remove(&body.credential_ref);
            Err(ApiError::bad_request("Device code expired; start again"))
        }
    }
}

/// Re-reads the live token's login and OAuth scopes and updates the identity
/// metadata. This is the permission re-inspection path.
pub async fn reinspect_identity(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let identity = state
        .storage
        .list_github_identities()?
        .into_iter()
        .find(|identity| identity.id == id)
        .ok_or_else(|| ApiError::not_found(format!("identity {id} not found")))?;
    let github = state.github_for_identity(&identity.id).ok_or_else(|| {
        ApiError::conflict("Store a token for this identity before re-inspecting it")
    })?;
    let viewer = github.viewer()?;
    let mut updated = identity;
    updated.status = "connected".to_string();
    updated.permissions = json!({
        "scopes": viewer.scopes,
        "login": viewer.login,
        "name": viewer.name,
    });
    state.storage.upsert_github_identity(&updated)?;
    Ok(Json(json!(updated)))
}

// -------------------------------------------------------- github job queue

pub async fn queue_refresh(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let project = crate::api::project_or_404(&state.storage, &id)?;
    crate::api::require_project_capability(&state, &actor, &project.id, ProjectCapability::Edit)?;
    let job = state.storage.enqueue_github_job(
        REPOSITORY_REFRESH,
        Some(&project.id),
        json!({"requested_by": actor.id}),
        100,
    )?;
    let activity = ActivityEvent::new(
        actor,
        "github_job",
        job.id.clone(),
        "queued",
        format!("Queued GitHub repository refresh for {}", project.name),
        Utc::now(),
    )
    .for_project(project.id.clone());
    state.storage.record_activity_event(&activity)?;
    Ok(Json(json!(job)))
}

#[derive(Deserialize)]
pub struct JobQuery {
    pub status: Option<String>,
}

pub async fn list_jobs(
    State(state): State<Arc<AppState>>,
    Query(query): Query<JobQuery>,
) -> ApiResult<Json<Value>> {
    let status = match query.status {
        Some(value) => Some(
            poc_storage::GithubJobStatus::parse(&value)
                .ok_or_else(|| ApiError::bad_request(format!("unknown job status {value}")))?,
        ),
        None => None,
    };
    Ok(Json(json!(state.storage.list_github_jobs(status, 200)?)))
}

pub async fn cancel_job(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    if !state.storage.cancel_github_job(&id)? {
        return Err(ApiError::conflict("Job is not cancellable"));
    }
    Ok(Json(json!({ "cancelled": id })))
}

/// Drains ready jobs immediately (the background worker does this on an
/// interval during `serve`).
pub async fn drain_jobs(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    let processed = crate::github_worker::process_ready_jobs(state, 20).await?;
    Ok(Json(json!({ "processed": processed })))
}

// ------------------------------------------------------- identity credentials

#[derive(Deserialize)]
pub struct IdentityTokenRequest {
    pub token: String,
}

/// Stores a GitHub token pasted in the UI in the OS credential store and
/// activates the client. The token is never returned, logged, or written to
/// SQLite.
pub async fn set_identity_token(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
    Json(body): Json<IdentityTokenRequest>,
) -> ApiResult<Json<Value>> {
    let token = body.token.trim().to_string();
    if token.is_empty() {
        return Err(ApiError::bad_request("Token must not be empty"));
    }
    let identity = state
        .storage
        .list_github_identities()?
        .into_iter()
        .find(|identity| identity.id == id)
        .ok_or_else(|| ApiError::not_found(format!("identity {id} not found")))?;
    crate::github_connection::store_token(
        state.credential_store.as_ref(),
        &identity.credential_ref,
        &token,
    )
    .map_err(ApiError::internal)?;
    let mut updated = identity;
    updated.status = "connected".to_string();
    state.storage.upsert_github_identity(&updated)?;
    if let Ok(client) = poc_adapters::HttpGithubClient::new(poc_adapters::Secret::new(token)) {
        state.register_github_client(&updated.id, Arc::new(client));
    }
    let activity = ActivityEvent::new(
        actor,
        "github_identity",
        updated.id.clone(),
        "credential_stored",
        format!("GitHub token stored for identity {}", updated.id),
        Utc::now(),
    );
    state.storage.record_activity_event(&activity)?;
    Ok(Json(json!({ "id": updated.id, "status": updated.status })))
}

// ---------------------------------------------------- identity switching

/// Lists every registered identity with whether its session is stored and
/// which one is currently active.
pub async fn github_connections(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    let identities = state.storage.list_github_identities()?;
    let connected = state.connected_github_identity_ids();
    let active = state.active_github_identity();
    Ok(Json(json!(identities
        .iter()
        .map(|identity| json!({
            "id": identity.id,
            "login": identity.login,
            "operator_id": identity.operator_id,
            "app_kind": identity.app_kind,
            "status": identity.status,
            "credential_ref": identity.credential_ref,
            "connected": connected.contains(&identity.id),
            "active": active.as_deref() == Some(identity.id.as_str()),
        }))
        .collect::<Vec<_>>())))
}

pub async fn activate_github_connection(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let identity = state
        .storage
        .list_github_identities()?
        .into_iter()
        .find(|identity| identity.id == id)
        .ok_or_else(|| ApiError::not_found(format!("identity {id} not found")))?;
    if state.github_for_identity(&identity.id).is_none() {
        return Err(ApiError::conflict(
            "Store a token for this identity before activating it",
        ));
    }
    state.set_active_github_identity(Some(identity.id.clone()));
    crate::settings_service::set_plain(
        &state.storage,
        crate::settings_service::ACTIVE_GITHUB_IDENTITY,
        &identity.id,
    )?;
    let activity = ActivityEvent::new(
        actor,
        "github_identity",
        identity.id.clone(),
        "activated",
        format!("Activated GitHub identity `{}`", identity.login),
        Utc::now(),
    );
    state.storage.record_activity_event(&activity)?;
    Ok(Json(json!({ "active": identity.id })))
}

/// Re-reads tokens from the credential store (for example after the CLI stored
/// one) without restarting the server.
pub async fn reload_github_connections(
    State(state): State<Arc<AppState>>,
) -> ApiResult<Json<Value>> {
    let clients =
        crate::github_connection::load_connections(&state.storage, state.credential_store.as_ref())
            .map_err(ApiError::internal)?;
    state.replace_github_clients(clients);
    Ok(Json(json!({
        "connected": state.connected_github_identity_ids(),
        "active": state.active_github_identity(),
    })))
}
