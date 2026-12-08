use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Deserialize)]
pub struct NotificationQuery {
    unread: Option<bool>,
    limit: Option<usize>,
}

pub async fn list_notifications(
    State(state): State<Arc<AppState>>,
    Query(query): Query<NotificationQuery>,
) -> ApiResult<Json<Value>> {
    let notifications = state.storage.list_notifications(
        query.unread.unwrap_or(false),
        query.limit.unwrap_or(100).min(500),
    )?;
    Ok(Json(json!(notifications)))
}

pub async fn unread_count(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({
        "unread": state.storage.unread_notification_count()?
    })))
}

pub async fn mark_read(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    if !state.storage.mark_notification_read(&id)? {
        return Err(ApiError::not_found(format!("notification {id} not found")));
    }
    Ok(Json(json!({ "read": id })))
}

pub async fn mark_all_read(State(state): State<Arc<AppState>>) -> ApiResult<Json<Value>> {
    let marked = state.storage.mark_all_notifications_read()?;
    Ok(Json(json!({ "marked": marked })))
}
