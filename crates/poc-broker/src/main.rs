use poc_adapters::secrets::KeyringCredentialStore;
use poc_broker::{
    router, Broker, BrokerState, DeviceFlowProvider, LiveAccountVerifier, LiveDeviceFlow,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn default_data_dir() -> PathBuf {
    if let Ok(value) = std::env::var("RIVET_BROKER_DATA_DIR") {
        return PathBuf::from(value);
    }
    #[cfg(windows)]
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("RivetBroker");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/rivet-broker");
    }
    PathBuf::from("broker-data")
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == flag)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

fn print_help() {
    println!(
        "Rivet GitHub authorization broker

Usage: poc-broker [--data-dir <dir>] <command>

Commands:
  init                                    Create the broker database
  create-token --operator <operator-id>    Create/rotate an operator token (printed once)
  disable-operator --operator <id>         Disable an operator's tokens
  revoke-operator --operator <id>          Alias for disable-operator
  grant --operator <id> --project <id> --student <id> --repository <owner/name> --repository-id <id> --owner-account-id <id> [--write] [--by <admin-id>]
                                           Allow a student's authorization for one immutable repository
  revoke-student --student <id> [--by <operator-id>]
                                           Delete the stored credential and revoke the student
  status --student <id>                    Show authorization metadata (never tokens)
  audit --student <id> [--limit <n>]       Show the broker audit trail
  verify-audit                             Recompute the whole audit hash chain
  check-credentials                        Compare database metadata with the credential store
  backup [--path <dir>]                    Verified database copy + credential-reference manifest
  restore-check --backup <dir|file>        Read-only preflight of a candidate database
  restore --backup <dir|file>              Replace the live database only after a successful preflight
  serve [--host <address>] [--port <port>] Start the broker HTTP API

Configuration:
  RIVET_GITHUB_APP_CLIENT_ID       GitHub App client id for device flow
  RIVET_GITHUB_APP_CLIENT_SECRET   Client secret if the App requires one
  RIVET_BROKER_DATA_DIR           Data directory
Secrets are stored in the OS credential store under the RivetBroker namespace.
A database backup never contains credentials; restore is refused when the
credential store does not satisfy the backed-up references."
    );
}

fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join("broker.sqlite3")
}

fn candidate_path(backup: &str) -> PathBuf {
    let path = PathBuf::from(backup);
    if path.is_dir() {
        path.join("broker.sqlite3")
    } else {
        path
    }
}

fn credential_store() -> KeyringCredentialStore {
    KeyringCredentialStore::new("RivetBroker")
}

async fn run(args: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    let mut args = args;
    let mut data_dir = default_data_dir();
    if let Some(index) = args.iter().position(|arg| arg == "--data-dir") {
        let value = args
            .get(index + 1)
            .cloned()
            .ok_or("--data-dir requires a value")?;
        data_dir = PathBuf::from(value);
        args.drain(index..=index + 1);
    }
    let command = args.first().cloned().unwrap_or_else(|| "help".to_string());

    match command.as_str() {
        "help" | "--help" | "-h" => print_help(),
        "init" => {
            std::fs::create_dir_all(&data_dir)?;
            Broker::open(db_path(&data_dir))?;
            println!("Broker initialized at {}", db_path(&data_dir).display());
        }
        "create-token" => {
            let operator =
                flag_value(&args[1..], "--operator").ok_or("create-token requires --operator")?;
            let broker = Broker::open(db_path(&data_dir))?;
            let token = broker.create_operator_token(&operator)?;
            println!("Operator token for {operator} (shown once):");
            println!("{token}");
            println!("Store it only in the cockpit's OS credential store.");
        }
        "disable-operator" | "revoke-operator" => {
            let operator = flag_value(&args[1..], "--operator")
                .ok_or("operator revocation requires --operator")?;
            let broker = Broker::open(db_path(&data_dir))?;
            let disabled = broker.disable_operator(&operator)?;
            if !disabled {
                return Err(format!("unknown operator {operator}").into());
            }
            println!("Operator {operator} revoked; existing tokens are disabled.");
        }
        "grant" => {
            let student = flag_value(&args[1..], "--student").ok_or("grant requires --student")?;
            let repository =
                flag_value(&args[1..], "--repository").ok_or("grant requires --repository")?;
            let repository_id = flag_value(&args[1..], "--repository-id")
                .ok_or("grant requires --repository-id")?;
            let owner_account_id = flag_value(&args[1..], "--owner-account-id")
                .ok_or("grant requires --owner-account-id")?;
            let granted_by =
                flag_value(&args[1..], "--by").unwrap_or_else(|| "broker-admin".to_string());
            let broker = Broker::open(db_path(&data_dir))?;
            let operator_id =
                flag_value(&args[1..], "--operator").ok_or("grant requires --operator")?;
            let project_id =
                flag_value(&args[1..], "--project").ok_or("grant requires --project")?;
            broker.grant_git_access(
                &poc_broker::GitGrant {
                    operator_id: &operator_id,
                    project_id: &project_id,
                    student_id: &student,
                    repository: &repository,
                    repository_id: &repository_id,
                    owner_account_id: &owner_account_id,
                    write: args[1..].iter().any(|arg| arg == "--write"),
                },
                &granted_by,
            )?;
            println!(
                "Granted {operator_id} Git access to {repository} for {student} in {project_id}"
            );
        }
        "revoke-student" => {
            let student =
                flag_value(&args[1..], "--student").ok_or("revoke-student requires --student")?;
            let operator =
                flag_value(&args[1..], "--by").unwrap_or_else(|| "broker-admin".to_string());
            let broker = Broker::open(db_path(&data_dir))?;
            broker.revoke_student(&student, &operator, &credential_store())?;
            println!("Student {student} revoked; credential deleted and audit recorded.");
        }
        "status" => {
            let student = flag_value(&args[1..], "--student").ok_or("status requires --student")?;
            let broker = Broker::open(db_path(&data_dir))?;
            let student = broker
                .student(&student)?
                .ok_or_else(|| format!("student {student} is not registered"))?;
            println!("{}", serde_json::to_string_pretty(&student)?);
        }
        "audit" => {
            let student = flag_value(&args[1..], "--student").ok_or("audit requires --student")?;
            let limit: usize = flag_value(&args[1..], "--limit")
                .unwrap_or_else(|| "50".to_string())
                .parse()?;
            let broker = Broker::open(db_path(&data_dir))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&broker.list_audit(&student, limit)?)?
            );
        }
        "verify-audit" => {
            let broker = Broker::open(db_path(&data_dir))?;
            let verification = broker.verify_audit_chain()?;
            println!("{}", serde_json::to_string_pretty(&verification)?);
            if !verification.valid {
                return Err(format!(
                    "audit chain is invalid at entry {:?}: {:?}",
                    verification.broken_at, verification.reason
                )
                .into());
            }
        }
        "check-credentials" => {
            let broker = Broker::open(db_path(&data_dir))?;
            let issues = broker.check_credential_consistency(&credential_store())?;
            println!("{}", serde_json::to_string_pretty(&issues)?);
            if !issues.is_empty() {
                return Err(format!(
                    "credential store is inconsistent with the broker database ({} issues)",
                    issues.len()
                )
                .into());
            }
        }
        "backup" => {
            let directory = flag_value(&args[1..], "--path")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    data_dir
                        .join("backups")
                        .join(chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string())
                });
            let broker = Broker::open(db_path(&data_dir))?;
            let report = broker.backup_to(&directory.join("broker.sqlite3"))?;
            // Credential references (never secrets) let an operator see which
            // OS credential-store entries must survive a restore.
            let refs: Vec<serde_json::Value> = broker
                .list_students()?
                .into_iter()
                .map(|student| {
                    serde_json::json!({
                        "student_id": student.student_id,
                        "credential_ref": student.credential_ref,
                        "status": student.authorization_status,
                    })
                })
                .collect();
            let manifest = serde_json::json!({
                "report": report,
                "credentials": refs,
                "note": "This backup contains no secrets. Restore the OS credential store entries listed here before restoring the database."
            });
            let manifest_path = directory.join("manifest.json");
            std::fs::write(&manifest_path, serde_json::to_string_pretty(&manifest)?)?;
            println!("{}", serde_json::to_string_pretty(&manifest)?);
            println!("Backup manifest: {}", manifest_path.display());
        }
        "restore-check" | "restore" => {
            let backup = flag_value(&args[1..], "--backup").ok_or("restore requires --backup")?;
            let candidate = candidate_path(&backup);
            let report = Broker::restore_preflight(&candidate, &credential_store())?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if !report.can_restore {
                return Err(format!(
                    "restore refused: {} preflight issue(s); database and credential store were not changed",
                    report.issues.len()
                )
                .into());
            }
            if command == "restore-check" {
                return Ok(());
            }
            std::fs::create_dir_all(&data_dir)?;
            let live = db_path(&data_dir);
            if live.exists() {
                let preserved = data_dir.join("broker.pre-restore.sqlite3");
                std::fs::copy(&live, &preserved)?;
                println!("Existing database preserved at {}", preserved.display());
            }
            std::fs::copy(&candidate, &live)?;
            // A stale WAL from a previous process must not be replayed onto the
            // restored database.
            for suffix in ["-wal", "-shm"] {
                let path = data_dir.join(format!("broker.sqlite3{suffix}"));
                if path.exists() {
                    std::fs::remove_file(path)?;
                }
            }
            println!("Restored broker database from {}", candidate.display());
            println!("Re-run verify-audit and check-credentials on the restored database.");
        }
        "serve" => {
            let host = flag_value(&args[1..], "--host").unwrap_or_else(|| "127.0.0.1".to_string());
            let port: u16 = flag_value(&args[1..], "--port")
                .unwrap_or_else(|| "8790".to_string())
                .parse()?;
            std::fs::create_dir_all(&data_dir)?;
            let broker = Arc::new(Broker::open(db_path(&data_dir))?);
            let credentials = Arc::new(KeyringCredentialStore::new("RivetBroker"));
            let device = LiveDeviceFlow::from_env()?
                .map(|flow| Arc::new(flow) as Arc<dyn DeviceFlowProvider>);
            if device.is_none() {
                eprintln!("warning: RIVET_GITHUB_APP_CLIENT_ID is not set; authorization endpoints will fail closed");
            }
            let state = Arc::new(BrokerState {
                broker,
                credentials,
                device,
                verifier: Arc::new(LiveAccountVerifier),
                pending: Mutex::new(HashMap::new()),
                leases: Mutex::new(HashMap::new()),
                last_github_call: Mutex::new(HashMap::new()),
                github_call_interval: Duration::from_secs(2),
            });
            let address: SocketAddr = format!("{host}:{port}").parse()?;
            let listener = tokio::net::TcpListener::bind(address).await?;
            println!("Rivet broker listening on http://{address}");
            println!("Data directory: {}", data_dir.display());
            axum::serve(listener, router(state)).await?;
        }
        other => {
            eprintln!("Unknown command: {other}");
            print_help();
            return Err("unknown command".into());
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
