//! Durable GitHub job worker.
//!
//! Jobs are persisted in SQLite, so a rate limit or restart delays work instead
//! of losing it. Failures are classified: rate limits and transient network
//! errors retry with a delay, credential/permission errors are permanent.

use crate::state::AppState;
use chrono::{Duration, Utc};
use poc_adapters::github::GithubClient;
use poc_adapters::GithubError;
use poc_core::actions::{ActionItem, Severity};
use poc_core::actors::Actor;
use poc_core::domain::RepositoryLink;
use poc_core::ids::{ActionItemId, RequirementId};
use poc_core::requirements::RequirementStatus;
use poc_storage::{GithubJob, StorageError};
use std::collections::HashSet;
use std::sync::Arc;

pub const REPOSITORY_REFRESH: &str = "repository_refresh";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobFailure {
    pub message: String,
    pub retry_after: Option<Duration>,
    pub permanent: bool,
}

impl JobFailure {
    pub fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retry_after: None,
            permanent: true,
        }
    }

    pub fn retryable(message: impl Into<String>, seconds: i64) -> Self {
        Self {
            message: message.into(),
            retry_after: Some(Duration::seconds(seconds)),
            permanent: false,
        }
    }
}

impl From<GithubError> for JobFailure {
    fn from(error: GithubError) -> Self {
        match &error {
            GithubError::PrimaryRateLimit { .. } | GithubError::SecondaryRateLimit { .. } => {
                JobFailure::retryable(error.to_string(), 120)
            }
            GithubError::Network { .. } | GithubError::Service { .. } => {
                JobFailure::retryable(error.to_string(), 30)
            }
            _ => JobFailure::permanent(error.to_string()),
        }
    }
}

async fn execute_job(state: Arc<AppState>, job: &GithubJob) -> Result<(), JobFailure> {
    match job.kind.as_str() {
        REPOSITORY_REFRESH => {
            let project_id = job
                .project_id
                .clone()
                .ok_or_else(|| JobFailure::permanent("Job has no project"))?;
            let repository = state
                .storage
                .list_repositories(&project_id)
                .map_err(|error| JobFailure::permanent(error.to_string()))?
                .into_iter()
                .next()
                .ok_or_else(|| JobFailure::permanent("No repository linked to project"))?;
            let project = state
                .storage
                .get_project(&project_id)
                .map_err(storage_failure)?
                .ok_or_else(|| JobFailure::permanent("Project no longer exists"))?;
            let github = if !project.student_ids.is_empty() {
                let operator = job
                    .payload
                    .get("requested_by")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| {
                        JobFailure::permanent("Requeue this refresh as an authorized operator")
                    })?;
                let account = state
                    .storage
                    .get_operator_account(operator)
                    .map_err(storage_failure)?
                    .ok_or_else(|| JobFailure::permanent("Requesting operator no longer exists"))?;
                let actor = Actor::new(
                    account.operator_id,
                    poc_core::actors::ActorType::Operator,
                    account.display_name,
                )
                .map_err(|error| JobFailure::permanent(error.to_string()))?;
                crate::api::require_project_capability(
                    &state,
                    &actor,
                    &project_id,
                    poc_core::permissions::ProjectCapability::Edit,
                )
                .map_err(|error| JobFailure::permanent(error.to_string()))?;
                crate::github_connection::brokered_repository_client(
                    &state,
                    &actor,
                    &project,
                    &repository,
                )
                .await
                .map_err(|error| {
                    if error.status.is_server_error() {
                        JobFailure::retryable(error.to_string(), 30)
                    } else {
                        JobFailure::permanent(error.to_string())
                    }
                })?
                .ok_or_else(|| JobFailure::permanent("No brokered repository is linked"))?
            } else {
                crate::github_connection::client_for_project(&state, &project_id)
                    .map_err(JobFailure::permanent)?
                    .ok_or_else(|| JobFailure::retryable("No GitHub identity is connected", 60))?
            };
            tokio::task::spawn_blocking(move || {
                let info = github.repository(&repository.owner, &repository.name)?;
                let mut updated = repository;
                updated.default_branch = Some(info.default_branch);
                updated.url = Some(info.html_url);
                updated.updated_at = Utc::now();
                state
                    .storage
                    .upsert_repository(&updated, &Actor::automation("github-worker"))
                    .map_err(storage_failure)?;
                sync_traceability(&state, &updated, github.as_ref())?;
                Ok(())
            })
            .await
            .map_err(|_| JobFailure::retryable("Repository refresh task failed", 30))?
        }
        other => Err(JobFailure::permanent(format!(
            "Unsupported job kind: {other}"
        ))),
    }
}

fn storage_failure(error: poc_storage::StorageError) -> JobFailure {
    JobFailure::permanent(error.to_string())
}

/// Links requirement ids mentioned in PR titles/bodies and commit messages,
/// advances early requirements to `linked_to_pr`, and keeps review items in
/// sync with the open PR list.
fn sync_traceability(
    state: &AppState,
    repository: &RepositoryLink,
    github: &dyn GithubClient,
) -> Result<(), JobFailure> {
    let storage = &state.storage;
    let project_id = repository.project_id.clone();
    let automation = Actor::automation("github-sync");
    let requirement_ids: HashSet<String> = storage
        .list_requirements(&project_id)
        .map_err(storage_failure)?
        .into_iter()
        .map(|requirement| requirement.id.to_string())
        .collect();

    let pulls = github
        .pull_requests(&repository.owner, &repository.name)
        .map_err(JobFailure::from)?;
    let mut open_review_sources: Vec<String> = Vec::new();
    for pull in &pulls {
        let reference = format!("{}/{}#{}", repository.owner, repository.name, pull.number);
        let _ = storage.cache_github_entity(
            "github_pull",
            &reference,
            &project_id,
            &pull.title,
            &format!("{} {}", pull.author, pull.body),
        );
        if pull.state == "open" {
            let source = format!("github:pr_review:{reference}");
            open_review_sources.push(source.clone());
            let action = ActionItem::new(
                ActionItemId::generate(),
                project_id.clone(),
                format!("PR #{} awaiting review: {}", pull.number, pull.title),
                source,
                Severity::Medium,
                Utc::now(),
            );
            let _ = storage.upsert_action(&action);
        }
        for id in poc_core::extract_requirement_ids(&format!("{} {}", pull.title, pull.body)) {
            if !requirement_ids.contains(&id) {
                continue;
            }
            let requirement_id =
                RequirementId::new(id).map_err(|error| JobFailure::permanent(error.to_string()))?;
            storage
                .add_requirement_link(&project_id, &requirement_id, "pr", &reference, &automation)
                .map_err(storage_failure)?;
            if let Some(requirement) = storage
                .get_requirement(&project_id, &requirement_id)
                .map_err(storage_failure)?
            {
                if matches!(
                    requirement.status,
                    RequirementStatus::NotStarted
                        | RequirementStatus::InDevelopment
                        | RequirementStatus::Reopened
                ) {
                    let _ = storage.transition_requirement(
                        &project_id,
                        &requirement_id,
                        RequirementStatus::LinkedToPr,
                        &automation,
                        None,
                    );
                }
            }
        }
    }

    // Review items for PRs that are no longer open are resolved.
    for action in storage
        .list_actions(None, Some(&project_id), 500)
        .map_err(storage_failure)?
    {
        if action.source.starts_with("github:pr_review:")
            && !action.status.is_closed()
            && !open_review_sources.contains(&action.source)
        {
            let _ = storage.resolve_action_by_source(&project_id, &action.source, &automation);
        }
    }

    let commits = github
        .commits(&repository.owner, &repository.name, 50)
        .map_err(JobFailure::from)?;
    for commit in &commits {
        for id in poc_core::extract_requirement_ids(&commit.message) {
            if !requirement_ids.contains(&id) {
                continue;
            }
            let requirement_id =
                RequirementId::new(id).map_err(|error| JobFailure::permanent(error.to_string()))?;
            storage
                .add_requirement_link(
                    &project_id,
                    &requirement_id,
                    "commit",
                    &commit.sha,
                    &automation,
                )
                .map_err(storage_failure)?;
        }
    }
    Ok(())
}

/// Claims and runs ready jobs. Returns how many jobs were processed.
pub async fn process_ready_jobs(state: Arc<AppState>, limit: usize) -> Result<usize, StorageError> {
    if state.connected_github_identity_ids().is_empty()
        && state
            .storage
            .get_setting(crate::settings_service::BROKER_URL)?
            .is_none()
    {
        return Ok(0);
    }
    let mut processed = 0;
    for _ in 0..limit {
        let Some(job) = state.storage.claim_next_github_job(Utc::now())? else {
            break;
        };
        match execute_job(state.clone(), &job).await {
            Ok(()) => state.storage.complete_github_job(&job.id)?,
            Err(failure) => {
                let run_after = Utc::now() + failure.retry_after.unwrap_or(Duration::seconds(30));
                state.storage.retry_github_job(
                    &job.id,
                    &failure.message,
                    run_after,
                    failure.permanent,
                )?;
            }
        }
        processed += 1;
    }
    Ok(processed)
}

pub fn spawn_github_worker(state: Arc<AppState>, interval: std::time::Duration) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval.max(std::time::Duration::from_secs(5)));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let state = state.clone();
            let _ = process_ready_jobs(state, 10).await;
        }
    });
}
