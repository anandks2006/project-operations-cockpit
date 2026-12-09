//! Individual operator accounts, password hashing, and cookie sessions.

use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, CurrentOperator};
use argon2::password_hash::{
    rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use argon2::Argon2;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderName, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use poc_core::activity::ActivityEvent;
use poc_core::actors::{Actor, ActorType};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

pub const SESSION_COOKIE: &str = "poc_session";
pub const SESSION_DAYS: i64 = 7;
const MIN_PASSWORD_CHARS: usize = 10;
const MAX_FAILURES: u32 = 5;
const LOCKOUT_SECONDS: i64 = 60;

#[derive(Default)]
struct Attempt {
    failures: u32,
    locked_until: Option<DateTime<Utc>>,
}

static ATTEMPTS: LazyLock<Mutex<HashMap<String, Attempt>>> = LazyLock::new(Default::default);

/// Argon2id password hash with a random salt.
pub fn hash_password(password: &str) -> Result<String, String> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(format!(
            "Password must be at least {MIN_PASSWORD_CHARS} characters"
        ));
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| error.to_string())
}

pub fn verify_password(password: &str, encoded: &str) -> bool {
    PasswordHash::new(encoded)
        .map(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
        .unwrap_or(false)
}

/// 256-bit random session token, hex encoded.
pub fn generate_session_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Only the hash of the session token is persisted.
pub fn hash_session_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(name, _)| *name == SESSION_COOKIE)
        .map(|(_, value)| value.to_string())
}

fn session_cookie(token: &str) -> String {
    format!(
        "{SESSION_COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}",
        SESSION_DAYS * 24 * 60 * 60
    )
}

fn clear_session_cookie() -> String {
    format!("{SESSION_COOKIE}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0")
}

fn unauthorized(message: &str) -> ApiError {
    ApiError::new(StatusCode::UNAUTHORIZED, message)
}

fn clean_display_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(ApiError::bad_request(
            "Display name must be between 1 and 80 characters",
        ));
    }
    Ok(name.to_string())
}

fn check_throttle(operator_id: &str) -> Result<(), ApiError> {
    let attempts = ATTEMPTS
        .lock()
        .map_err(|_| ApiError::internal("auth lock"))?;
    if let Some(attempt) = attempts.get(operator_id) {
        if let Some(locked_until) = attempt.locked_until {
            if locked_until > Utc::now() {
                let seconds = (locked_until - Utc::now()).num_seconds().max(1);
                return Err(ApiError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    format!("Too many failed attempts; retry in {seconds}s"),
                ));
            }
        }
    }
    Ok(())
}

fn record_failure(operator_id: &str) {
    if let Ok(mut attempts) = ATTEMPTS.lock() {
        let attempt = attempts.entry(operator_id.to_string()).or_default();
        attempt.failures += 1;
        if attempt.failures >= MAX_FAILURES {
            attempt.locked_until = Some(Utc::now() + Duration::seconds(LOCKOUT_SECONDS));
            attempt.failures = 0;
        }
    }
}

fn clear_failures(operator_id: &str) {
    if let Ok(mut attempts) = ATTEMPTS.lock() {
        attempts.remove(operator_id);
    }
}

/// Resolves the operator from the session cookie without failing when there
/// is no valid session (used by the status endpoint).
fn resolve_operator(state: &AppState, headers: &HeaderMap) -> ApiResult<Option<Actor>> {
    let Some(token) = cookie_token(headers) else {
        return Ok(None);
    };
    let Some(session) = state.storage.find_session(&hash_session_token(&token))? else {
        return Ok(None);
    };
    if session.expires_at <= Utc::now() {
        state.storage.delete_session(&hash_session_token(&token))?;
        return Ok(None);
    }
    let Some(account) = state.storage.get_operator_account(&session.operator_id)? else {
        return Ok(None);
    };
    Ok(Some(
        Actor::new(
            account.operator_id,
            ActorType::Operator,
            account.display_name,
        )
        .map_err(|error| ApiError::bad_request(error.to_string()))?,
    ))
}

fn record_auth_activity(state: &AppState, actor: &Actor, operation: &str, summary: &str) {
    let activity = ActivityEvent::new(
        actor.clone(),
        "auth",
        actor.id.clone(),
        operation,
        summary.to_string(),
        Utc::now(),
    );
    // Auth auditing must never block a successful sign-in on a logging error,
    // but failures should be visible in server logs.
    if let Err(error) = state.storage.record_activity_event(&activity) {
        tracing::warn!(%error, "failed to record auth activity");
    }
}

async fn create_session(state: &AppState, operator_id: &str) -> ApiResult<(String, Actor)> {
    let account = state
        .storage
        .get_operator_account(operator_id)?
        .ok_or_else(|| unauthorized("Unknown operator"))?;
    // Record operator↔device attribution for this sign-in.
    let (device_id, device_name) = crate::device::ensure_device_identity(&state.storage)?;
    state
        .storage
        .register_operator_device(&device_id, operator_id, &device_name)?;
    state.storage.delete_expired_sessions(Utc::now())?;
    let token = generate_session_token();
    state.storage.create_session(
        &hash_session_token(&token),
        operator_id,
        Utc::now() + Duration::days(SESSION_DAYS),
    )?;
    let actor = Actor::new(
        account.operator_id,
        ActorType::Operator,
        account.display_name,
    )
    .map_err(|error| ApiError::bad_request(error.to_string()))?;
    Ok((token, actor))
}

/// Middleware that rejects requests without a valid session and attaches the
/// authenticated operator to the request.
pub async fn require_auth(
    State(state): State<Arc<AppState>>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let token = cookie_token(request.headers()).ok_or_else(|| unauthorized("Sign in required"))?;
    let token_hash = hash_session_token(&token);
    let session = state
        .storage
        .find_session(&token_hash)?
        .ok_or_else(|| unauthorized("Session invalid; sign in again"))?;
    if session.expires_at <= Utc::now() {
        state.storage.delete_session(&token_hash)?;
        return Err(unauthorized("Session expired; sign in again"));
    }
    let account = state
        .storage
        .get_operator_account(&session.operator_id)?
        .ok_or_else(|| unauthorized("Account no longer exists"))?;
    let actor = Actor::new(
        account.operator_id,
        ActorType::Operator,
        account.display_name,
    )
    .map_err(|error| ApiError::bad_request(error.to_string()))?;
    request.extensions_mut().insert(CurrentOperator(actor));
    Ok(next.run(request).await)
}

pub async fn status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let accounts = state.storage.list_operator_accounts()?;
    let current = resolve_operator(&state, &headers)?;
    Ok(Json(json!({
        "authenticated": current.is_some(),
        "operator": current,
        "operators": accounts.iter().map(|account| json!({
            "operator_id": account.operator_id,
            "display_name": account.display_name,
            "password_set": account.password_set(),
        })).collect::<Vec<_>>(),
        "session_days": SESSION_DAYS,
    })))
}

#[derive(Deserialize)]
pub struct SetupRequest {
    pub operator_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    pub password: String,
    pub confirm_password: String,
}

/// First-run password setup. Only works while the account has no password.
pub async fn setup(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SetupRequest>,
) -> ApiResult<([(HeaderName, String); 1], Json<Value>)> {
    if body.password != body.confirm_password {
        return Err(ApiError::bad_request("Passwords do not match"));
    }
    let account = state
        .storage
        .get_operator_account(&body.operator_id)?
        .ok_or_else(|| unauthorized("Unknown operator"))?;
    if account.password_set() {
        return Err(ApiError::conflict(
            "A password is already configured for this operator; sign in instead",
        ));
    }
    let display_name = body
        .display_name
        .as_deref()
        .map(clean_display_name)
        .transpose()?;
    let hash = hash_password(&body.password).map_err(ApiError::bad_request)?;
    state
        .storage
        .set_operator_password(&body.operator_id, &hash)?;
    if let Some(display_name) = display_name.as_deref() {
        state
            .storage
            .set_operator_display_name(&body.operator_id, display_name)?;
    }
    let (token, actor) = create_session(&state, &body.operator_id).await?;
    record_auth_activity(
        &state,
        &actor,
        "account_setup",
        "Operator set up an account password",
    );
    Ok((
        [(header::SET_COOKIE, session_cookie(&token))],
        Json(json!({ "operator": actor })),
    ))
}

#[derive(Deserialize)]
pub struct LoginRequest {
    pub operator_id: String,
    pub password: String,
}

pub async fn login(
    State(state): State<Arc<AppState>>,
    Json(body): Json<LoginRequest>,
) -> ApiResult<([(HeaderName, String); 1], Json<Value>)> {
    let account = state.storage.get_operator_account(&body.operator_id)?;
    let Some(account) = account else {
        return Err(unauthorized("Invalid operator or password"));
    };
    check_throttle(&body.operator_id)?;
    let Some(hash) = account.password_hash.as_deref() else {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "No password is configured for this operator; complete setup first",
        ));
    };
    if !verify_password(&body.password, hash) {
        record_failure(&body.operator_id);
        return Err(unauthorized("Invalid operator or password"));
    }
    clear_failures(&body.operator_id);
    let (token, actor) = create_session(&state, &body.operator_id).await?;
    record_auth_activity(&state, &actor, "login", "Operator signed in");
    Ok((
        [(header::SET_COOKIE, session_cookie(&token))],
        Json(json!({ "operator": actor })),
    ))
}

pub async fn logout(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> ApiResult<([(HeaderName, String); 1], Json<Value>)> {
    let actor = resolve_operator(&state, &headers)?;
    if let Some(token) = cookie_token(&headers) {
        state.storage.delete_session(&hash_session_token(&token))?;
    }
    if let Some(actor) = actor {
        record_auth_activity(&state, &actor, "logout", "Operator signed out");
    }
    Ok((
        [(header::SET_COOKIE, clear_session_cookie())],
        Json(json!({ "signed_out": true })),
    ))
}

#[derive(Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

/// Changes the signed-in operator's password and invalidates every session,
/// including the current one; the client must sign in again.
pub async fn change_password(
    State(state): State<Arc<AppState>>,
    axum::Extension(CurrentOperator(actor)): axum::Extension<CurrentOperator>,
    Json(body): Json<ChangePasswordRequest>,
) -> ApiResult<Json<Value>> {
    let account = state
        .storage
        .get_operator_account(&actor.id)?
        .ok_or_else(|| unauthorized("Unknown operator"))?;
    let Some(hash) = account.password_hash.as_deref() else {
        return Err(unauthorized("No password configured"));
    };
    if !verify_password(&body.current_password, hash) {
        return Err(unauthorized("Current password is incorrect"));
    }
    let new_hash = hash_password(&body.new_password).map_err(ApiError::bad_request)?;
    state.storage.set_operator_password(&actor.id, &new_hash)?;
    state.storage.delete_sessions_for_operator(&actor.id)?;
    record_auth_activity(
        &state,
        &actor,
        "password_changed",
        "Operator changed their password",
    );
    Ok(Json(json!({ "changed": true, "reauthenticate": true })))
}

#[derive(Deserialize)]
pub struct UpdateProfileRequest {
    pub display_name: String,
}

pub async fn update_profile(
    State(state): State<Arc<AppState>>,
    axum::Extension(CurrentOperator(actor)): axum::Extension<CurrentOperator>,
    Json(body): Json<UpdateProfileRequest>,
) -> ApiResult<Json<Value>> {
    let display_name = clean_display_name(&body.display_name)?;
    state
        .storage
        .set_operator_display_name(&actor.id, &display_name)?;
    let updated = Actor::new(actor.id, ActorType::Operator, display_name)
        .map_err(|error| ApiError::bad_request(error.to_string()))?;
    record_auth_activity(
        &state,
        &updated,
        "profile_updated",
        "Operator changed their display name",
    );
    Ok(Json(json!({ "operator": updated })))
}
