//! Local per-student GitHub browser profiles.
//!
//! Rivet manages an isolated WebView2 profile directory per student per
//! operator device and launches a native helper window. It never reads
//! cookies or profile contents, and only one window may be active at a time.

use crate::device;
use crate::error::{ApiError, ApiResult};
use crate::state::{AppState, CurrentOperator};
use axum::extract::{Path, State};
use axum::{Extension, Json};
use chrono::Utc;
use poc_core::activity::ActivityEvent;
use poc_core::actors::Actor;
use poc_core::ids::StudentId;
use poc_storage::BrowserProfile;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path as FsPath, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, LazyLock, Mutex};

const ACTIVE_LOCK: &str = ".active.lock";

struct ActiveBrowser {
    student_id: StudentId,
    child: Child,
}

static ACTIVE: LazyLock<Mutex<Option<ActiveBrowser>>> = LazyLock::new(|| Mutex::new(None));

/// Replicates only browser-profile metadata. The snapshot contains no cookies,
/// profile bytes or tokens, and the profile directory is never synchronized.
fn record_profile_event(
    state: &AppState,
    actor: &Actor,
    student_id: &StudentId,
    profile: &BrowserProfile,
    operation: &str,
) -> ApiResult<()> {
    let snapshot =
        serde_json::to_value(profile).map_err(|error| ApiError::internal(error.to_string()))?;
    crate::api::record_event(
        &state.storage,
        actor,
        "browser_profile",
        student_id.as_str(),
        None,
        operation,
        snapshot,
    )
}

pub fn profile_root(data_dir: &FsPath) -> PathBuf {
    data_dir.join("browser-profiles")
}

/// Opaque local profile directory. It is deliberately outside every project
/// workspace and is never returned through the API.
pub fn profile_directory(data_dir: &FsPath, device_id: &str, student_id: &str) -> PathBuf {
    profile_root(data_dir).join(format!("{device_id}-{student_id}"))
}

pub fn lock_path(data_dir: &FsPath) -> PathBuf {
    profile_root(data_dir).join(ACTIVE_LOCK)
}

pub fn browser_command(
    executable: &FsPath,
    profile: &FsPath,
    lock: &FsPath,
    title: &str,
) -> Command {
    let mut command = Command::new(executable);
    command
        .arg("--profile")
        .arg(profile)
        .arg("--lock")
        .arg(lock)
        .arg("--title")
        .arg(title)
        .arg("--url")
        .arg("https://github.com");
    command
}

fn helper_executable() -> Result<PathBuf, ApiError> {
    let current = std::env::current_exe().map_err(|error| ApiError::internal(error.to_string()))?;
    let directory = current
        .parent()
        .ok_or_else(|| ApiError::internal("executable has no directory"))?;
    let name = if cfg!(windows) {
        "poc-browser.exe"
    } else {
        "poc-browser"
    };
    let path = directory.join(name);
    if !path.is_file() {
        return Err(ApiError::internal(format!(
            "browser helper not found at {}",
            path.display()
        )));
    }
    Ok(path)
}

/// Returns the active student after cleaning up a window that has closed.
fn active_student() -> Option<StudentId> {
    let mut active = ACTIVE.lock().ok()?;
    reap_closed_browser(&mut active);
    active.as_ref().map(|browser| browser.student_id.clone())
}

fn reap_closed_browser(active: &mut Option<ActiveBrowser>) {
    let exited = match active.as_mut() {
        Some(browser) => matches!(browser.child.try_wait(), Ok(Some(_))),
        None => false,
    };
    if exited {
        *active = None;
    }
}

pub async fn browser_profile_status(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let student_id = StudentId::new(id)?;
    let student = state
        .storage
        .get_student(&student_id)?
        .ok_or_else(|| ApiError::not_found(format!("student {student_id} not found")))?;
    let (device_id, _) = device::ensure_device_identity(&state.storage)?;
    let directory = profile_directory(&state.data_dir, &device_id, student_id.as_str());
    let mut profile = state.storage.browser_profile(&student_id, &device_id)?;
    let active = active_student();
    if active.is_none() {
        if let Some(current) = profile.as_mut() {
            if current.status == "active" {
                state
                    .storage
                    .set_browser_profile_status(&student_id, &device_id, "closed")?;
                current.status = "closed".to_string();
                record_profile_event(
                    state.as_ref(),
                    &actor,
                    &student_id,
                    current,
                    "status_changed",
                )?;
            }
        }
    }
    let confirmed_state = profile
        .as_ref()
        .map(|item| item.confirmed_session_state.clone())
        .unwrap_or_else(|| "unknown".to_string());
    let confirmed_at = profile.as_ref().and_then(|item| item.session_confirmed_at);
    Ok(Json(json!({
        "student_id": student.id,
        "student_name": student.display_name,
        "device_id": device_id,
        "profile": profile,
        "directory_exists": directory.is_dir(),
        "active": active.as_ref() == Some(&student_id),
        "active_student_id": active,
        "session_state": "unknown",
        "operator_confirmed_state": confirmed_state,
        "operator_confirmed_at": confirmed_at,
        "note": "Rivet never reads cookies or profile contents; GitHub sign-in state is unknown unless the operator confirms it."
    })))
}

#[derive(Deserialize)]
pub struct SessionConfirmation {
    pub state: String,
}

/// Records the operator's observation of the GitHub session in the helper.
/// Nothing is read from the WebView2 profile; this is metadata only.
pub async fn confirm_browser_session(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
    Json(body): Json<SessionConfirmation>,
) -> ApiResult<Json<Value>> {
    let student_id = StudentId::new(id)?;
    let student = state
        .storage
        .get_student(&student_id)?
        .ok_or_else(|| ApiError::not_found(format!("student {student_id} not found")))?;
    if !matches!(body.state.as_str(), "signed_in" | "signed_out") {
        return Err(ApiError::bad_request(
            "state must be signed_in or signed_out",
        ));
    }
    let (device_id, _) = device::ensure_device_identity(&state.storage)?;
    let profile =
        state
            .storage
            .confirm_browser_session(&student_id, &device_id, &body.state, &actor.id)?;
    record_profile_event(
        state.as_ref(),
        &actor,
        &student_id,
        &profile,
        "session_confirmed",
    )?;
    let activity = ActivityEvent::new(
        actor,
        "browser_profile",
        student_id.as_str(),
        "session_confirmed",
        format!(
            "Operator confirmed {} for {} ({})",
            body.state, student.display_name, student.id
        ),
        Utc::now(),
    );
    state.storage.record_activity_event(&activity)?;
    Ok(Json(json!({
        "confirmed": true,
        "state": profile.confirmed_session_state,
        "confirmed_by": profile.session_confirmed_by,
        "confirmed_at": profile.session_confirmed_at,
    })))
}

/// Opens the native helper window for this student. Only one window may be
/// active on a device.
pub async fn open_browser(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let student_id = StudentId::new(id)?;
    let student = state
        .storage
        .get_student(&student_id)?
        .ok_or_else(|| ApiError::not_found(format!("student {student_id} not found")))?;
    let mut active = ACTIVE
        .lock()
        .map_err(|_| ApiError::internal("browser lock poisoned"))?;
    reap_closed_browser(&mut active);
    if let Some(browser) = active.as_ref() {
        return Err(ApiError::conflict(format!(
            "Close the active browser window for {} first",
            browser.student_id
        )));
    }
    let (device_id, _) = device::ensure_device_identity(&state.storage)?;
    let directory = profile_directory(&state.data_dir, &device_id, student_id.as_str());
    std::fs::create_dir_all(&directory).map_err(|error| ApiError::internal(error.to_string()))?;
    let executable = helper_executable()?;
    let title = format!("Rivet - GitHub - {} ({})", student.display_name, student.id);
    let child = browser_command(&executable, &directory, &lock_path(&state.data_dir), &title)
        .spawn()
        .map_err(|error| ApiError::internal(format!("could not launch browser helper: {error}")))?;
    *active = Some(ActiveBrowser {
        student_id: student_id.clone(),
        child,
    });
    let profile = state.storage.upsert_browser_profile(
        &student_id,
        student.github_account_id.as_deref(),
        &device_id,
        &format!("{device_id}-{student_id}"),
        "active",
    )?;
    record_profile_event(
        state.as_ref(),
        &actor,
        &student_id,
        &profile,
        "status_changed",
    )?;
    let activity = ActivityEvent::new(
        actor,
        "browser_profile",
        student_id.as_str(),
        "opened",
        format!("GitHub browser window opened for {}", student.display_name),
        Utc::now(),
    );
    state.storage.record_activity_event(&activity)?;
    Ok(Json(json!({ "active": true, "profile": profile })))
}

/// Deletes the local profile directory. Refused while its window is active;
/// GitHub sign-in state is never inspected.
pub async fn reset_browser_profile(
    State(state): State<Arc<AppState>>,
    Extension(CurrentOperator(actor)): Extension<CurrentOperator>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let student_id = StudentId::new(id)?;
    let student = state
        .storage
        .get_student(&student_id)?
        .ok_or_else(|| ApiError::not_found(format!("student {student_id} not found")))?;
    let mut active = ACTIVE
        .lock()
        .map_err(|_| ApiError::internal("browser lock poisoned"))?;
    reap_closed_browser(&mut active);
    if active
        .as_ref()
        .is_some_and(|browser| browser.student_id == student_id)
    {
        return Err(ApiError::conflict(
            "Close the browser window before resetting its profile",
        ));
    }
    let (device_id, _) = device::ensure_device_identity(&state.storage)?;
    let directory = profile_directory(&state.data_dir, &device_id, student_id.as_str());
    if directory.exists() {
        std::fs::remove_dir_all(&directory)
            .map_err(|error| ApiError::internal(error.to_string()))?;
    }
    if state
        .storage
        .browser_profile(&student_id, &device_id)?
        .is_none()
    {
        state.storage.upsert_browser_profile(
            &student_id,
            student.github_account_id.as_deref(),
            &device_id,
            &format!("{device_id}-{student_id}"),
            "signed_out",
        )?;
    }
    state
        .storage
        .set_browser_profile_status(&student_id, &device_id, "signed_out")?;
    state
        .storage
        .clear_browser_session_confirmation(&student_id, &device_id)?;
    let profile = state
        .storage
        .browser_profile(&student_id, &device_id)?
        .ok_or_else(|| ApiError::internal("browser profile missing after reset"))?;
    record_profile_event(
        state.as_ref(),
        &actor,
        &student_id,
        &profile,
        "status_changed",
    )?;
    let activity = ActivityEvent::new(
        actor,
        "browser_profile",
        student_id.as_str(),
        "reset",
        format!(
            "Local GitHub browser profile reset for {}",
            student.display_name
        ),
        Utc::now(),
    );
    state.storage.record_activity_event(&activity)?;
    Ok(Json(json!({ "reset": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_directories_are_isolated_per_student_and_device() {
        let data = FsPath::new("C:/data");
        let a = profile_directory(data, "dev-a", "student-1");
        let b = profile_directory(data, "dev-a", "student-2");
        let c = profile_directory(data, "dev-b", "student-1");
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with(profile_root(data)));
        assert!(!a.starts_with(data.join("workspaces")));
        assert!(lock_path(data).ends_with(ACTIVE_LOCK));
    }

    #[test]
    fn browser_command_passes_no_secrets() {
        let command = browser_command(
            FsPath::new("poc-browser.exe"),
            FsPath::new("C:/profiles/dev-a-student-1"),
            FsPath::new("C:/profiles/.active.lock"),
            "Rivet - GitHub - Ada",
        );
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert!(args.contains(&"--profile".to_string()));
        assert!(args.contains(&"C:/profiles/dev-a-student-1".to_string()));
        assert!(!args
            .iter()
            .any(|arg| arg.to_lowercase().contains("token")
                || arg.to_lowercase().contains("password")));
    }
}
