use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, CurrentOperator};
use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use chrono::Utc;
use poc_core::activity::ActivityEvent;
use poc_storage::ApprovalStatus;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub async fn list_sessions(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    Ok(Json(json!(state.storage.list_agent_sessions(100)?)))
}

pub async fn session_detail(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let session = state
        .storage
        .get_agent_session(&id)?
        .ok_or_else(|| ApiError::not_found(format!("agent session {id} not found")))?;
    Ok(Json(json!({
        "session": session,
        "calls": state.storage.list_agent_tool_calls(&id, 200)?,
    })))
}

pub async fn end_session(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state.storage.end_agent_session(&id)?;
    let activity = ActivityEvent::new(
        actor,
        "agent_session",
        id.clone(),
        "ended",
        "Agent session ended by operator",
        Utc::now(),
    );
    state.storage.record_activity_event(&activity)?;
    Ok(Json(json!({ "ended": id })))
}

#[derive(Deserialize)]
pub struct ApprovalQuery {
    status: Option<String>,
}

pub async fn list_approvals(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ApprovalQuery>,
) -> ApiResult<Json<Value>> {
    let status = match query.status {
        Some(value) => Some(
            ApprovalStatus::parse(&value)
                .ok_or_else(|| ApiError::bad_request(format!("unknown approval status {value}")))?,
        ),
        None => None,
    };
    Ok(Json(json!(state
        .storage
        .list_agent_approvals(status, 200)?)))
}

#[derive(Deserialize)]
pub struct ApprovalDecision {
    approve: bool,
}

pub async fn decide_approval(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
    Json(body): Json<ApprovalDecision>,
) -> ApiResult<Json<Value>> {
    let status = state
        .storage
        .decide_agent_approval(&id, body.approve, &actor.id)?;
    let activity = ActivityEvent::new(
        actor,
        "agent_approval",
        id.clone(),
        if body.approve { "approved" } else { "denied" },
        format!("Agent tool approval {id}: {}", status.as_str()),
        Utc::now(),
    );
    state.storage.record_activity_event(&activity)?;
    Ok(Json(json!({ "id": id, "status": status })))
}
