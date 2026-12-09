//! Executes durable bulk-operation runs.

use crate::automation::run_operator_checks;
use crate::error::ApiError;
use crate::state::AppState;
use poc_core::actors::{Actor, ActorType};
use poc_storage::{BulkItemStatus, BulkRunStatus, StorageError};
use serde::Serialize;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BulkExecutionReport {
    pub run_id: String,
    pub processed: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub final_status: Option<BulkRunStatus>,
}

/// Runs every pending item of a bulk run. Items are independent: one failure
/// does not stop the others, and successful items are never repeated on retry.
pub async fn execute_bulk_run(
    state: Arc<AppState>,
    run_id: &str,
) -> Result<BulkExecutionReport, StorageError> {
    let run = state
        .storage
        .get_bulk_run(run_id)?
        .ok_or_else(|| StorageError::InvalidState(format!("unknown bulk run {run_id}")))?;
    let actor = state
        .storage
        .get_operator_account(&run.requested_by)?
        .map(|account| {
            Actor::new(
                account.operator_id,
                ActorType::Operator,
                account.display_name,
            )
        })
        .transpose()
        .map_err(|error| StorageError::InvalidState(error.to_string()))?;
    state.storage.start_bulk_run(run_id)?;
    let mut processed = 0;
    let mut succeeded = 0;
    let mut failed = 0;

    while let Some(item) = state.storage.claim_next_bulk_item(run_id)? {
        let outcome = async {
            let actor = actor
                .clone()
                .ok_or_else(|| ApiError::forbidden("Requesting operator no longer exists"))?;
            let project = crate::api::project_or_404(&state.storage, item.project_id.as_str())?;
            run_operator_checks(state.clone(), actor, project).await
        }
        .await;
        match outcome {
            Ok(summary) => {
                succeeded += 1;
                state.storage.finish_bulk_item(
                    &item.id,
                    BulkItemStatus::Succeeded,
                    Some(&serde_json::to_value(summary)?),
                    None,
                )?;
            }
            Err(error) => {
                failed += 1;
                state.storage.finish_bulk_item(
                    &item.id,
                    BulkItemStatus::Failed,
                    None,
                    Some(&error.to_string()),
                )?;
            }
        }
        processed += 1;
    }

    let final_status = state.storage.finalize_bulk_run(run_id)?;
    if let Some(status) = final_status {
        let progress = state.storage.bulk_progress(run_id)?;
        state.storage.create_notification(
            "bulk_run",
            &format!("Bulk run {}", status.as_str()),
            &format!(
                "{} project(s): {} succeeded, {} failed",
                progress.total(),
                progress.succeeded,
                progress.failed
            ),
            None,
        )?;
    }

    Ok(BulkExecutionReport {
        run_id: run_id.to_string(),
        processed,
        succeeded,
        failed,
        final_status,
    })
}

/// Periodically executes pending runs. A single failing run does not stop
/// others, and cancellation is honoured between items.
pub fn spawn_bulk_worker(state: Arc<AppState>, interval: std::time::Duration) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval.max(std::time::Duration::from_secs(5)));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let Ok(runs) = state.storage.list_bulk_runs(20) else {
                continue;
            };
            for run in runs
                .into_iter()
                .filter(|run| run.status == BulkRunStatus::Pending)
            {
                let _ = execute_bulk_run(state.clone(), &run.id).await;
            }
        }
    });
}
