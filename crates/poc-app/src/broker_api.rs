use crate::api::{project_or_404, require_project_capability};
use crate::broker_client::{BrokerClient, BrokerClientError};
use crate::error::{ApiError, ApiResult};
use crate::settings_service;
use crate::state::{AppState, CurrentOperator};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use poc_adapters::secrets::Secret;
use poc_core::domain::GithubAuthorizationState;
use poc_core::ids::StudentId;
use poc_core::permissions::ProjectCapability;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub(crate) fn broker_error(error: BrokerClientError) -> ApiError {
    match error {
        BrokerClientError::NotConfigured | BrokerClientError::NoToken => {
            ApiError::bad_request(error.to_string())
        }
        BrokerClientError::Unauthorized(_) => ApiError::forbidden(error.to_string()),
        BrokerClientError::Unavailable(_) => {
            ApiError::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
        }
        BrokerClientError::Broker { .. } => {
            ApiError::new(StatusCode::BAD_GATEWAY, error.to_string())
        }
        BrokerClientError::Storage(_) => ApiError::internal(error.to_string()),
    }
}

fn client_for(state: &AppState, operator_id: &str) -> Result<BrokerClient, BrokerClientError> {
    BrokerClient::from_config(&state.storage, state.credential_store.as_ref(), operator_id)
}

pub(crate) async fn broker_status_value(state: &AppState, operator_id: &str) -> ApiResult<Value> {
    let broker_url = settings_service::get_plain(&state.storage, settings_service::BROKER_URL)?;
    let operator_token_set = state
        .credential_store
        .get(settings_service::BROKER_CREDENTIAL_SERVICE, operator_id)
        .ok()
        .map(|credential| credential.is_some());
    let mut reachable = false;
    let mut health = Value::Null;
    let mut error = operator_token_set
        .is_none()
        .then(|| "OS credential store is unavailable".to_owned());
    if broker_url.is_some() && operator_token_set == Some(true) {
        match client_for(state, operator_id) {
            Ok(client) => match client.health().await {
                Ok(value) => {
                    reachable = true;
                    health = value;
                }
                Err(problem) => error = Some(problem.to_string()),
            },
            Err(problem) => error = Some(problem.to_string()),
        }
    }
    Ok(json!({
        "configured": broker_url.is_some(),
        "broker_url": broker_url,
        "operator_token_set": operator_token_set,
        "reachable": reachable,
        "health": health,
        "error": error,
    }))
}

pub async fn broker_status(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
) -> ApiResult<Json<Value>> {
    Ok(Json(broker_status_value(state.as_ref(), &actor.id).await?))
}

#[derive(Deserialize)]
pub struct BrokerTokenRequest {
    pub token: String,
}

/// Stores the signed-in operator's broker token in the OS credential store.
pub async fn set_broker_token(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Json(body): Json<BrokerTokenRequest>,
) -> ApiResult<Json<Value>> {
    let token = body.token.trim();
    if token.is_empty() {
        return Err(ApiError::bad_request("token must not be empty"));
    }
    state
        .credential_store
        .set(
            settings_service::BROKER_CREDENTIAL_SERVICE,
            &actor.id,
            &Secret::new(token),
        )
        .map_err(|error| ApiError::internal(error.to_string()))?;
    Ok(Json(json!({ "stored": true, "operator_id": actor.id })))
}

pub async fn delete_broker_token(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
) -> ApiResult<Json<Value>> {
    state
        .credential_store
        .delete(settings_service::BROKER_CREDENTIAL_SERVICE, &actor.id)
        .map_err(|error| ApiError::internal(error.to_string()))?;
    Ok(Json(json!({ "deleted": true, "operator_id": actor.id })))
}

#[derive(Deserialize)]
pub struct StartAuthorizationRequest {
    pub project_id: String,
}

pub async fn start_student_authorization(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(student_id): Path<String>,
    Json(body): Json<StartAuthorizationRequest>,
) -> ApiResult<Json<Value>> {
    let student_id = StudentId::new(student_id)?;
    let student = state
        .storage
        .get_student(&student_id)?
        .ok_or_else(|| ApiError::not_found(format!("student {student_id} not found")))?;
    let account_id = student.github_account_id.clone().ok_or_else(|| {
        ApiError::bad_request("Record the student's GitHub username candidate first")
    })?;
    let project = project_or_404(&state.storage, &body.project_id)?;
    require_project_capability(&state, &actor, &project.id, ProjectCapability::Edit)?;
    let client = client_for(&state, &actor.id).map_err(broker_error)?;
    let response = client
        .start_authorization(student_id.as_str(), project.id.as_str(), &account_id)
        .await
        .map_err(broker_error)?;
    Ok(Json(response))
}

pub async fn poll_student_authorization(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(student_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let student_id = StudentId::new(student_id)?;
    let client = client_for(&state, &actor.id).map_err(broker_error)?;
    let response = client
        .poll_authorization(student_id.as_str())
        .await
        .map_err(broker_error)?;
    if response.get("status").and_then(Value::as_str) == Some("authorized") {
        let account_id = response
            .get("github_account_id")
            .and_then(Value::as_str)
            .ok_or_else(|| ApiError::internal("broker omitted the account id"))?;
        let login = response
            .get("github_login")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // Authenticated binding: the broker proved this account with GET /user.
        state.storage.set_student_github_identity(
            &student_id,
            Some(login),
            Some(account_id),
            None,
            GithubAuthorizationState::Authorized,
            &actor,
            Some("broker device flow"),
            false,
        )?;
    }
    Ok(Json(response))
}

pub async fn student_authorization(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(student_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let student_id = StudentId::new(student_id)?;
    let client = client_for(&state, &actor.id).map_err(broker_error)?;
    let response = client
        .authorization(student_id.as_str())
        .await
        .map_err(broker_error)?;
    Ok(Json(response))
}

pub async fn revoke_student_authorization(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(student_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let student_id = StudentId::new(student_id)?;
    let identity = state
        .storage
        .student_github_identity(&student_id)?
        .ok_or_else(|| ApiError::not_found(format!("student {student_id} not found")))?;
    let client = client_for(&state, &actor.id).map_err(broker_error)?;
    let response = client
        .revoke(student_id.as_str())
        .await
        .map_err(broker_error)?;
    state.storage.set_student_github_identity(
        &student_id,
        identity.username.as_deref(),
        identity.account_id.as_deref(),
        identity.profile_url.as_deref(),
        GithubAuthorizationState::Revoked,
        &actor,
        Some("broker revocation"),
        false,
    )?;
    Ok(Json(response))
}
