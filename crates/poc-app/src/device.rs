//! Stable per-installation device identity.
//!
//! The device id lives in local settings (never synchronized as a credential),
//! while operator↔device attribution is recorded in `operator_devices`.

use poc_storage::Storage;

pub const DEVICE_ID_KEY: &str = "device_id";
pub const DEVICE_NAME_KEY: &str = "device_name";

pub fn ensure_device_identity(
    storage: &Storage,
) -> Result<(String, String), poc_storage::StorageError> {
    let device_id = match storage.get_setting(DEVICE_ID_KEY)? {
        Some(value) => value,
        None => {
            let value = format!("dev-{}", uuid::Uuid::new_v4().simple());
            storage.set_setting(DEVICE_ID_KEY, &value)?;
            value
        }
    };
    let device_name = match storage.get_setting(DEVICE_NAME_KEY)? {
        Some(value) => value,
        None => {
            let value =
                std::env::var("COMPUTERNAME").unwrap_or_else(|_| "operator-device".to_string());
            storage.set_setting(DEVICE_NAME_KEY, &value)?;
            value
        }
    };
    Ok((device_id, device_name))
}
