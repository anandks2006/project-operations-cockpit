//! Pilot readiness gate (PRD 13.5), deterministic and local.

use poc_adapters::workspace::{validate_bindings, WorkspaceBinding};
use poc_storage::Storage;
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessStatus {
    Pass,
    Warn,
    Fail,
}

impl ReadinessStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ReadinessStatus::Pass => "PASS",
            ReadinessStatus::Warn => "WARN",
            ReadinessStatus::Fail => "FAIL",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReadinessCheck {
    pub name: String,
    pub status: ReadinessStatus,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ReadinessReport {
    pub checks: Vec<ReadinessCheck>,
}

impl ReadinessReport {
    pub fn failures(&self) -> usize {
        self.checks
            .iter()
            .filter(|check| check.status == ReadinessStatus::Fail)
            .count()
    }

    pub fn warnings(&self) -> usize {
        self.checks
            .iter()
            .filter(|check| check.status == ReadinessStatus::Warn)
            .count()
    }

    pub fn to_markdown(&self) -> String {
        let mut out = String::from("# Pilot readiness\n\n");
        out.push_str(&format!(
            "{} check(s): {} failed, {} warning(s).\n\n",
            self.checks.len(),
            self.failures(),
            self.warnings()
        ));
        out.push_str("| Check | Status | Detail |\n| --- | --- | --- |\n");
        for check in &self.checks {
            out.push_str(&format!(
                "| {} | {} | {} |\n",
                check.name,
                check.status.as_str(),
                check.detail.replace('|', "\\|")
            ));
        }
        out
    }
}

fn check(name: &str, outcome: Result<String, String>) -> ReadinessCheck {
    match outcome {
        Ok(detail) => ReadinessCheck {
            name: name.to_string(),
            status: ReadinessStatus::Pass,
            detail,
        },
        Err(detail) => ReadinessCheck {
            name: name.to_string(),
            status: ReadinessStatus::Fail,
            detail,
        },
    }
}

fn warn(name: &str, detail: String) -> ReadinessCheck {
    ReadinessCheck {
        name: name.to_string(),
        status: ReadinessStatus::Warn,
        detail,
    }
}

/// Runs the local checks that can be verified without external accounts:
/// database integrity, backup/restore, export, workspace isolation, and
/// outstanding human decisions.
pub fn run_readiness(
    storage: &Storage,
    _data_dir: &Path,
) -> Result<ReadinessReport, poc_storage::StorageError> {
    let mut checks = Vec::new();

    checks.push(check("Database integrity", {
        match storage.integrity_check() {
            Ok(value) if value == "ok" => Ok(value),
            Ok(value) => Err(value),
            Err(error) => Err(error.to_string()),
        }
    }));

    checks.push(check("Schema version", {
        match storage.schema_version() {
            Ok(version) if version >= 1 => Ok(format!("schema v{version}")),
            Ok(version) => Err(format!("unexpected schema v{version}")),
            Err(error) => Err(error.to_string()),
        }
    }));

    let backup_dir =
        std::env::temp_dir().join(format!("poc-readiness-{}", uuid::Uuid::new_v4().simple()));
    checks.push(check("Backup and restore round trip", {
        let outcome = (|| -> Result<String, String> {
            let backup_path = backup_dir.join("backup.sqlite3");
            let report = storage.backup_to(&backup_path).map_err(|e| e.to_string())?;
            if !report.verified {
                return Err("backup was not verified".to_string());
            }
            let restored = backup_dir.join("restored.sqlite3");
            storage
                .restore_to(&backup_path, &restored)
                .map_err(|e| e.to_string())?;
            Ok(format!("verified at {}", backup_path.display()))
        })();
        let _ = std::fs::remove_dir_all(&backup_dir);
        outcome
    }));

    checks.push(check("Operational export", {
        match storage.export_json() {
            Ok(export) => match export
                .get("tables")
                .and_then(|tables| tables.get("projects"))
            {
                Some(_) => Ok("export contains core tables".to_string()),
                None => Err("export is missing the projects table".to_string()),
            },
            Err(error) => Err(error.to_string()),
        }
    }));

    checks.push(check(
        "Workspace isolation",
        (|| -> Result<String, String> {
            let mut bindings = Vec::new();
            for workspace in storage.list_workspaces().map_err(|e| e.to_string())? {
                bindings.push(WorkspaceBinding::new(
                    workspace.project_id,
                    workspace.local_path.as_str(),
                ));
            }
            if bindings.is_empty() {
                return Ok("no workspaces configured".to_string());
            }
            validate_bindings(&bindings).map_err(|error| error.to_string())?;
            Ok(format!(
                "{} workspace path(s) do not overlap",
                bindings.len()
            ))
        })(),
    ));

    let conflicts = storage.open_conflicts()?;
    if conflicts.is_empty() {
        checks.push(ReadinessCheck {
            name: "Synchronization conflicts".to_string(),
            status: ReadinessStatus::Pass,
            detail: "none open".to_string(),
        });
    } else {
        checks.push(warn(
            "Synchronization conflicts",
            format!("{} open conflict(s) need a decision", conflicts.len()),
        ));
    }

    let approvals = storage.pending_approval_count()?;
    if approvals == 0 {
        checks.push(ReadinessCheck {
            name: "Agent approvals".to_string(),
            status: ReadinessStatus::Pass,
            detail: "none pending".to_string(),
        });
    } else {
        checks.push(warn(
            "Agent approvals",
            format!("{approvals} agent approval(s) waiting"),
        ));
    }

    let accounts = storage.list_operator_accounts()?;
    let unconfigured = accounts
        .iter()
        .filter(|account| !account.password_set())
        .count();
    if unconfigured == 0 {
        checks.push(ReadinessCheck {
            name: "Operator accounts".to_string(),
            status: ReadinessStatus::Pass,
            detail: format!("{} account(s) have passwords", accounts.len()),
        });
    } else {
        checks.push(warn(
            "Operator accounts",
            format!("{unconfigured} account(s) still need a password"),
        ));
    }

    let identities = storage.list_github_identities()?;
    if identities.is_empty() {
        checks.push(warn(
            "GitHub identity",
            "none registered; GitHub views stay unavailable".to_string(),
        ));
    } else {
        checks.push(ReadinessCheck {
            name: "GitHub identity".to_string(),
            status: ReadinessStatus::Pass,
            detail: format!("{} registered", identities.len()),
        });
    }

    Ok(ReadinessReport { checks })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_reports_pass_for_a_fresh_database() {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("cockpit.sqlite3")).unwrap();
        storage.migrate().unwrap();
        let report = run_readiness(&storage, directory.path()).unwrap();
        assert_eq!(report.failures(), 0, "{}", report.to_markdown());
        assert!(report
            .checks
            .iter()
            .any(|check| check.name == "Backup and restore round trip"
                && check.status == ReadinessStatus::Pass));
        let markdown = report.to_markdown();
        assert!(markdown.contains("Pilot readiness"));
        assert!(!markdown.contains("ghp_"));
    }
}
