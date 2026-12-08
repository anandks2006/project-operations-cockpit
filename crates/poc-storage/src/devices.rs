use crate::db::{parse_time, Storage};
use chrono::Utc;
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatorDevice {
    pub id: String,
    pub operator_id: String,
    pub device_name: String,
    pub created_at: chrono::DateTime<Utc>,
    pub last_seen_at: chrono::DateTime<Utc>,
}

impl Storage {
    /// Records that an operator signed in from a device. The device id is
    /// stable per installation; the operator id is the authenticated human.
    pub fn register_operator_device(
        &self,
        device_id: &str,
        operator_id: &str,
        device_name: &str,
    ) -> crate::error::Result<OperatorDevice> {
        let conn = self.conn()?;
        let now = Utc::now();
        conn.execute(
            "INSERT INTO operator_devices (id, operator_id, device_name, created_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(id) DO UPDATE SET
                operator_id = excluded.operator_id,
                device_name = excluded.device_name,
                last_seen_at = excluded.last_seen_at",
            params![device_id, operator_id, device_name, now.to_rfc3339()],
        )?;
        Ok(OperatorDevice {
            id: device_id.to_string(),
            operator_id: operator_id.to_string(),
            device_name: device_name.to_string(),
            created_at: now,
            last_seen_at: now,
        })
    }

    pub fn list_operator_devices(
        &self,
        operator_id: Option<&str>,
    ) -> crate::error::Result<Vec<OperatorDevice>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, operator_id, device_name, created_at, last_seen_at
             FROM operator_devices
             WHERE (?1 IS NULL OR operator_id = ?1)
             ORDER BY last_seen_at DESC",
        )?;
        let devices = stmt
            .query_map([operator_id], |row| {
                Ok(OperatorDevice {
                    id: row.get(0)?,
                    operator_id: row.get(1)?,
                    device_name: row.get(2)?,
                    created_at: parse_time(&row.get::<_, String>(3)?)
                        .map_err(crate::registry::conv_err)?,
                    last_seen_at: parse_time(&row.get::<_, String>(4)?)
                        .map_err(crate::registry::conv_err)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(devices)
    }
}
