use crate::api::project_or_404;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, CurrentOperator};
use crate::terminal::{TerminalError, TerminalManager};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use poc_adapters::workspace::{assert_project_isolation, WorkspaceBinding};
use poc_core::activity::ActivityEvent;
use poc_core::permissions::ProjectCapability;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path as FsPath;
use std::sync::Arc;

fn terminal_error(error: TerminalError) -> ApiError {
    match error {
        TerminalError::NotFound(_) => ApiError::not_found(error.to_string()),
        TerminalError::MissingDirectory(_) => ApiError::bad_request(error.to_string()),
        TerminalError::Io(_) | TerminalError::Pty(_) => {
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
        }
    }
}

pub async fn list_sessions(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let project = project_or_404(&state.storage, &id)?;
    Ok(Json(json!(state.terminals.list(Some(&project.id)))))
}

#[derive(Deserialize)]
pub struct CreateTerminalRequest {
    pub label: Option<String>,
}

pub async fn create_session(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
    Json(body): Json<CreateTerminalRequest>,
) -> ApiResult<Json<Value>> {
    let project = project_or_404(&state.storage, &id)?;
    let workspace = state.storage.get_workspace(&project.id)?.ok_or_else(|| {
        ApiError::conflict("Configure a project workspace before opening a terminal")
    })?;

    let mut bindings = Vec::new();
    for stored in state.storage.list_workspaces()? {
        bindings.push(WorkspaceBinding::new(
            stored.project_id,
            stored.local_path.as_str(),
        ));
    }
    assert_project_isolation(&bindings, &project.id, FsPath::new(&workspace.local_path))
        .map_err(|error| ApiError::bad_request(error.to_string()))?;

    let info = state
        .terminals
        .create(
            project.id.clone(),
            body.label,
            FsPath::new(&workspace.local_path),
        )
        .map_err(terminal_error)?;

    let activity = ActivityEvent::new(
        actor,
        "terminal",
        info.id.clone(),
        "created",
        format!("Terminal “{}” opened for {}", info.label, project.name),
        Utc::now(),
    )
    .for_project(project.id.clone());
    state.storage.record_activity_event(&activity)?;
    Ok(Json(json!(info)))
}

pub async fn terminate_session(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(session_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let info = state
        .terminals
        .session(&session_id)
        .map_err(terminal_error)?;
    crate::api::require_project_capability(
        &state,
        &actor,
        &info.project_id,
        ProjectCapability::Edit,
    )?;
    state
        .terminals
        .terminate(&session_id)
        .map_err(terminal_error)?;
    let activity = ActivityEvent::new(
        actor,
        "terminal",
        session_id.clone(),
        "terminated",
        format!("Terminal “{}” terminated", info.label),
        Utc::now(),
    )
    .for_project(info.project_id);
    state.storage.record_activity_event(&activity)?;
    Ok(Json(json!({ "terminated": session_id })))
}

#[derive(Deserialize)]
pub struct ResizeRequest {
    pub cols: u16,
    pub rows: u16,
}

pub async fn resize_session(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(session_id): Path<String>,
    Json(body): Json<ResizeRequest>,
) -> ApiResult<Json<Value>> {
    let info = state
        .terminals
        .session(&session_id)
        .map_err(terminal_error)?;
    crate::api::require_project_capability(
        &state,
        &actor,
        &info.project_id,
        ProjectCapability::Edit,
    )?;
    state
        .terminals
        .resize(&session_id, body.cols, body.rows)
        .map_err(terminal_error)?;
    Ok(Json(json!({ "resized": true })))
}

/// WebSocket upgrade for an existing session. Cookies authenticate the
/// upgrade because browsers cannot attach custom headers to WebSockets.
pub async fn terminal_ws(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(session_id): Path<String>,
    ws: WebSocketUpgrade,
) -> ApiResult<Response> {
    let info = state
        .terminals
        .session(&session_id)
        .map_err(terminal_error)?;
    crate::api::require_project_capability(
        &state,
        &actor,
        &info.project_id,
        ProjectCapability::Edit,
    )?;
    let manager = state.terminals.clone();
    Ok(ws.on_upgrade(move |socket| bridge(socket, manager, session_id)))
}

async fn bridge(socket: WebSocket, manager: Arc<TerminalManager>, session_id: String) {
    let Some(mut output) = manager.subscribe(&session_id) else {
        return;
    };
    let (mut sender, mut receiver) = socket.split();
    let forward = tokio::spawn(async move {
        loop {
            match output.recv().await {
                Ok(chunk) => {
                    if sender.send(Message::Binary(chunk)).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    while let Some(Ok(message)) = receiver.next().await {
        match message {
            Message::Text(text) => {
                let _ = manager.write(&session_id, text.as_bytes());
            }
            Message::Binary(bytes) => {
                let _ = manager.write(&session_id, &bytes);
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    forward.abort();
}
