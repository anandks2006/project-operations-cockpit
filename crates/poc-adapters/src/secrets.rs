use crate::error::CredentialError;
use std::collections::HashMap;
use std::sync::Mutex;

/// A secret value that never appears in Debug output and deliberately does
/// not implement Serialize, so it cannot leak into event payloads, logs, or
/// exports by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Explicit access for the one place that needs the raw value (a
    /// credential store or an authenticated request).
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret([REDACTED])")
    }
}

/// OS-backed credential storage interface. Tokens live here (or in an
/// encrypted fallback), never in SQLite project records.
pub trait CredentialStore: Send + Sync {
    fn set(&self, service: &str, account: &str, secret: &Secret) -> Result<(), CredentialError>;
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, CredentialError>;
    fn delete(&self, service: &str, account: &str) -> Result<(), CredentialError>;
}

/// Windows Credential Manager / macOS Keychain / Linux Secret Service via the
/// `keyring` crate.
pub struct KeyringCredentialStore {
    namespace: String,
}

impl KeyringCredentialStore {
    pub fn new(namespace: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
        }
    }

    #[cfg(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd"
    ))]
    fn entry(&self, service: &str, account: &str) -> Result<keyring::Entry, CredentialError> {
        keyring::Entry::new(&format!("{}:{service}", self.namespace), account)
            .map_err(|e| CredentialError::Store(e.to_string()))
    }

    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd"
    )))]
    fn entry(&self, _service: &str, _account: &str) -> Result<keyring::Entry, CredentialError> {
        Err(CredentialError::Store(format!(
            "Native credential storage for {} is unavailable on this platform",
            self.namespace
        )))
    }
}

impl CredentialStore for KeyringCredentialStore {
    fn set(&self, service: &str, account: &str, secret: &Secret) -> Result<(), CredentialError> {
        self.entry(service, account)?
            .set_password(secret.expose())
            .map_err(|e| CredentialError::Store(e.to_string()))
    }

    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, CredentialError> {
        match self.entry(service, account)?.get_password() {
            Ok(value) => Ok(Some(Secret::new(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(CredentialError::Store(e.to_string())),
        }
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), CredentialError> {
        match self.entry(service, account)?.delete_credential() {
            Ok(()) => Ok(()),
            Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(CredentialError::Store(e.to_string())),
        }
    }
}

/// In-memory store for tests and offline demos.
#[derive(Default)]
pub struct MemoryCredentialStore {
    values: Mutex<HashMap<(String, String), String>>,
}

impl MemoryCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn set(&self, service: &str, account: &str, secret: &Secret) -> Result<(), CredentialError> {
        self.values
            .lock()
            .map_err(|_| CredentialError::Store("lock poisoned".to_string()))?
            .insert(
                (service.to_string(), account.to_string()),
                secret.expose().to_string(),
            );
        Ok(())
    }

    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, CredentialError> {
        Ok(self
            .values
            .lock()
            .map_err(|_| CredentialError::Store("lock poisoned".to_string()))?
            .get(&(service.to_string(), account.to_string()))
            .map(Secret::new))
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), CredentialError> {
        self.values
            .lock()
            .map_err(|_| CredentialError::Store("lock poisoned".to_string()))?
            .remove(&(service.to_string(), account.to_string()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_debug_output_is_redacted() {
        let secret = Secret::new("ghp_abcdefghijklmnopqrstuvwxyz0123456789");
        let debug = format!("{secret:?}");
        assert!(!debug.contains("ghp_"));
        assert!(debug.contains("REDACTED"));
    }

    #[test]
    fn memory_store_round_trips_and_deletes() {
        let store = MemoryCredentialStore::new();
        let secret = Secret::new("token-value");
        assert!(store.get("github", "operator-a").unwrap().is_none());
        store.set("github", "operator-a", &secret).unwrap();
        assert_eq!(
            store.get("github", "operator-a").unwrap().unwrap().expose(),
            "token-value"
        );
        store.delete("github", "operator-a").unwrap();
        assert!(store.get("github", "operator-a").unwrap().is_none());
    }
}
