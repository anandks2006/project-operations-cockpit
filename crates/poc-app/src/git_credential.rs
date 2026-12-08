//! Git credential-helper bridge to the broker.
//!
//! Git invokes this with `get`, `store`, or `erase` plus key/value lines on
//! stdin. Only `get` does work: it asks the broker for a one-time, short-lived
//! lease for one repository and prints the credential for Git. Nothing is
//! persisted, and the operator token never appears in arguments or output.

use crate::broker_client::BrokerClient;
use poc_adapters::secrets::CredentialStore;
use poc_core::ids::{ProjectId, StudentId};
use poc_storage::Storage;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialContext {
    pub operator_id: String,
    pub student_id: StudentId,
    pub project_id: ProjectId,
    pub repository: String,
    pub repository_id: String,
    pub owner_account_id: String,
}

/// Parses Git's credential-helper key/value input.
pub fn parse_input(input: &str) -> HashMap<String, String> {
    input
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

/// The helper only answers for GitHub hosts; Git may otherwise invoke it for
/// unrelated remotes.
pub fn applies_to(input: &str) -> bool {
    match parse_input(input).get("host") {
        Some(host) => host.eq_ignore_ascii_case("github.com"),
        None => true,
    }
}

pub async fn run(
    action: &str,
    storage: &Storage,
    credentials: &dyn CredentialStore,
    context: &CredentialContext,
    input: &str,
) -> Result<Option<String>, String> {
    match action {
        "get" => {
            if !applies_to(input) {
                return Ok(None);
            }
            let client = BrokerClient::from_config(storage, credentials, &context.operator_id)
                .map_err(|error| error.to_string())?;
            let lease = client
                .create_git_lease(
                    context.student_id.as_str(),
                    context.project_id.as_str(),
                    &context.repository,
                    &context.repository_id,
                    &context.owner_account_id,
                )
                .await
                .map_err(|error| error.to_string())?;
            let lease_id = lease
                .get("lease_id")
                .and_then(|value| value.as_str())
                .ok_or_else(|| "broker did not return a lease id".to_string())?;
            let credential = client
                .redeem_lease(lease_id)
                .await
                .map_err(|error| error.to_string())?;
            let username = credential
                .get("username")
                .and_then(|value| value.as_str())
                .unwrap_or("x-access-token");
            let password = credential
                .get("password")
                .and_then(|value| value.as_str())
                .ok_or_else(|| "broker returned no credential".to_string())?;
            Ok(Some(format!("username={username}\npassword={password}\n")))
        }
        // Git asks helpers to persist credentials; this helper deliberately
        // does not, and `erase` only matters for helpers that do.
        "store" | "erase" => Ok(None),
        other => Err(format!("unsupported credential action: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poc_adapters::MemoryCredentialStore;

    fn storage() -> Storage {
        let storage = Storage::open_in_memory().unwrap();
        storage.migrate().unwrap();
        storage
    }

    fn context() -> CredentialContext {
        CredentialContext {
            operator_id: "operator-a".to_string(),
            student_id: StudentId::new("student-1").unwrap(),
            project_id: ProjectId::new("proj-1").unwrap(),
            repository: "student-1/repo".to_string(),
            repository_id: "12345".to_string(),
            owner_account_id: "424242".to_string(),
        }
    }

    #[test]
    fn git_protocol_input_is_parsed_and_host_checked() {
        let input = "protocol=https\nhost=github.com\npath=student-1/repo.git\n\n";
        assert_eq!(parse_input(input).get("host").unwrap(), "github.com");
        assert!(applies_to(input));
        assert!(!applies_to("protocol=https\nhost=example.com\n"));
    }

    #[tokio::test]
    async fn store_and_erase_are_no_ops_and_foreign_hosts_are_ignored() {
        let storage = storage();
        let credentials = MemoryCredentialStore::new();
        assert_eq!(
            run("store", &storage, &credentials, &context(), "")
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            run("erase", &storage, &credentials, &context(), "")
                .await
                .unwrap(),
            None
        );
        // A non-GitHub host is not answered, and no broker call is attempted.
        assert_eq!(
            run(
                "get",
                &storage,
                &credentials,
                &context(),
                "protocol=https\nhost=example.com\n"
            )
            .await
            .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn missing_broker_configuration_fails_without_leaking_anything() {
        let storage = storage();
        let credentials = MemoryCredentialStore::new();
        let error = run(
            "get",
            &storage,
            &credentials,
            &context(),
            "protocol=https\nhost=github.com\n",
        )
        .await
        .unwrap_err();
        assert!(error.contains("broker"));
        assert!(!error.contains("password"));
    }
}
