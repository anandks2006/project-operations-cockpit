use poc_adapters::secrets::KeyringCredentialStore;
use poc_broker::{
    router, Broker, BrokerState, DeviceFlowProvider, LiveAccountVerifier, LiveDeviceFlow,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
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
  grant --student <id> --repository <owner/name> --repository-id <id> --owner-account-id <id> --by <operator-id>
                                          Allow a student's authorization for one immutable repository
  status --student <id>                    Show authorization metadata (never tokens)
  audit --student <id> [--limit <n>]       Show the broker audit trail
  serve [--host <address>] [--port <port>] Start the broker HTTP API

Configuration:
  RIVET_GITHUB_APP_CLIENT_ID       GitHub App client id for device flow
  RIVET_GITHUB_APP_CLIENT_SECRET   Client secret if the App requires one
  RIVET_BROKER_DATA_DIR           Data directory
Secrets are stored in the OS credential store under the RivetBroker namespace."
    );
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
            Broker::open(data_dir.join("broker.sqlite3"))?;
            println!(
                "Broker initialized at {}",
                data_dir.join("broker.sqlite3").display()
            );
        }
        "create-token" => {
            let operator =
                flag_value(&args[1..], "--operator").ok_or("create-token requires --operator")?;
            let broker = Broker::open(data_dir.join("broker.sqlite3"))?;
            let token = broker.create_operator_token(&operator)?;
            println!("Operator token for {operator} (shown once):");
            println!("{token}");
            println!("Store it only in the cockpit's OS credential store.");
        }
        "disable-operator" => {
            let operator = flag_value(&args[1..], "--operator")
                .ok_or("disable-operator requires --operator")?;
            let broker = Broker::open(data_dir.join("broker.sqlite3"))?;
            let disabled = broker.disable_operator(&operator)?;
            println!("{disabled}");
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
            let broker = Broker::open(data_dir.join("broker.sqlite3"))?;
            broker.grant_repository(
                &student,
                &repository,
                &repository_id,
                &owner_account_id,
                &granted_by,
            )?;
            println!(
                "Granted {student} access to {repository} (repository id {repository_id}, owner {owner_account_id})"
            );
        }
        "status" => {
            let student = flag_value(&args[1..], "--student").ok_or("status requires --student")?;
            let broker = Broker::open(data_dir.join("broker.sqlite3"))?;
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
            let broker = Broker::open(data_dir.join("broker.sqlite3"))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&broker.list_audit(&student, limit)?)?
            );
        }
        "serve" => {
            let host = flag_value(&args[1..], "--host").unwrap_or_else(|| "127.0.0.1".to_string());
            let port: u16 = flag_value(&args[1..], "--port")
                .unwrap_or_else(|| "8790".to_string())
                .parse()?;
            std::fs::create_dir_all(&data_dir)?;
            let broker = Arc::new(Broker::open(data_dir.join("broker.sqlite3"))?);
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
