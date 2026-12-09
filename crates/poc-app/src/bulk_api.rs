use crate::api::{project_or_404, require_project_capability};
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, CurrentOperator};
use axum::extract::{Path, State};
use axum::{Extension, Json};
use poc_adapters::git::CliGitEngine;
use poc_core::actors::Actor;
use poc_core::ids::ProjectId;
use poc_core::permissions::ProjectCapability;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

async fn checked_projects(
    state: &AppState,
    actor: &Actor,
    ids: &[String],
) -> ApiResult<Vec<ProjectId>> {
    if ids.is_empty() {
        return Err(ApiError::bad_request("Select at least one project"));
    }
    let mut projects = Vec::new();
    for id in ids {
        let project = project_or_404(&state.storage, id)?;
        require_project_capability(state, actor, &project.id, ProjectCapability::Edit)?;
        projects.push(project.id);
    }
    projects.sort();
    projects.dedup();
    Ok(projects)
}

#[derive(Deserialize)]
pub struct BulkRequest {
    pub project_ids: Vec<String>,
}

/// Dry run: evaluates checks for every selected project without writing
/// execution records, attention items, or run rows.
pub async fn preview_checks(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Json(body): Json<BulkRequest>,
) -> ApiResult<Json<Value>> {
    let project_ids = checked_projects(&state, &actor, &body.project_ids).await?;
    let git = CliGitEngine::new();
    let mut previews = Vec::new();
    for project_id in project_ids {
        let project = project_or_404(&state.storage, project_id.as_str())?;
        let github = crate::github_connection::client_for_operator(&state, &actor, &project)
            .await
            .ok()
            .flatten();
        match crate::automation::preview_project_checks(
            &state.storage,
            &git,
            github.as_deref(),
            &project_id,
        ) {
            Ok(checks) => previews.push(json!({
                "project_id": project_id,
                "name": project.name,
                "checks": checks,
                "error": null,
            })),
            Err(error) => previews.push(json!({
                "project_id": project_id,
                "name": project.name,
                "checks": [],
                "error": error.to_string(),
            })),
        }
    }
    Ok(Json(json!({ "dry_run": true, "projects": previews })))
}

pub async fn create_run(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Json(body): Json<BulkRequest>,
) -> ApiResult<Json<Value>> {
    let project_ids = checked_projects(&state, &actor, &body.project_ids).await?;
    let (run, items) = state
        .storage
        .create_bulk_run("checks", &project_ids, &actor.id)?;
    Ok(Json(json!({ "run": run, "items": items })))
}

pub async fn list_runs(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    let runs = state.storage.list_bulk_runs(50)?;
    let mut out = Vec::new();
    for run in runs {
        let progress = state.storage.bulk_progress(&run.id)?;
        out.push(json!({ "run": run, "progress": progress }));
    }
    Ok(Json(json!(out)))
}

pub async fn get_run(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let run = state
        .storage
        .get_bulk_run(&id)?
        .ok_or_else(|| ApiError::not_found(format!("bulk run {id} not found")))?;
    Ok(Json(json!({
        "run": run,
        "items": state.storage.list_bulk_items(&id)?,
        "progress": state.storage.bulk_progress(&id)?,
    })))
}

pub async fn execute_run(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let worker_state = state.clone();
    let report = tokio::task::spawn_blocking(move || {
        crate::bulk_runner::execute_bulk_run(&worker_state, &id)
    })
    .await
    .map_err(|error| ApiError::internal(error.to_string()))??;
    Ok(Json(json!(report)))
}

pub async fn cancel_run(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state.storage.cancel_bulk_run(&id)?;
    Ok(Json(json!({ "cancelled": id })))
}

/// Requeues only failed/cancelled items; successful projects are untouched.
pub async fn retry_run(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let retried = state.storage.retry_failed_bulk_items(&id)?;
    Ok(Json(json!({ "retried": retried })))
}
