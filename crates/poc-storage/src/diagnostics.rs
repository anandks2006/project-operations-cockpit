use crate::db::{Storage, EXPORT_TABLES};
use crate::error::Result;
use crate::models::DiagnosticReport;
use chrono::Utc;
use poc_core::redaction::redact_secrets;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

impl Storage {
    /// Builds a secret-free diagnostic report for support and operational
    /// health checks. No paths beyond the database location, and no
    /// credentials, are included.
    pub fn diagnostics(&self, app_version: &str) -> Result<DiagnosticReport> {
        let mut counts = BTreeMap::new();
        for table in EXPORT_TABLES {
            counts.insert(table.to_string(), self.table_count(table)?);
        }
        counts.insert(
            "event_pending".to_string(),
            self.table_count("event_pending")?,
        );
        let outbox = self.outbox_stats()?;
        counts.insert("event_outbox_pending".to_string(), outbox.pending);
        let conflicts = self.open_conflicts()?.len() as i64;
        Ok(DiagnosticReport {
            generated_at: Utc::now(),
            app_version: app_version.to_string(),
            schema_version: self.schema_version()?,
            database_location: self.location().to_string(),
            integrity: self.integrity_check()?,
            counts,
            pending_events: outbox.pending,
            open_conflicts: conflicts,
            last_sync_at: self.sync_state_get("last_sync_at")?,
        })
    }

    /// Writes a support bundle: diagnostics, the operational export, recent
    /// activity, and open sync conflicts. Every text file is passed through
    /// secret redaction before touching disk.
    pub fn write_diagnostic_bundle(
        &self,
        directory: impl AsRef<Path>,
        app_version: &str,
    ) -> Result<Vec<PathBuf>> {
        let directory = directory.as_ref();
        std::fs::create_dir_all(directory)?;
        let mut written = Vec::new();

        let mut write = |name: &str, content: String| -> Result<()> {
            let path = directory.join(name);
            std::fs::write(&path, redact_secrets(&content))?;
            written.push(path);
            Ok(())
        };

        write(
            "diagnostics.md",
            self.diagnostics(app_version)?.to_markdown(),
        )?;
        write(
            "export.json",
            serde_json::to_string_pretty(&self.export_json()?)?,
        )?;
        write(
            "activity.json",
            serde_json::to_string_pretty(&self.list_activity(500, None)?)?,
        )?;
        write(
            "sync-conflicts.json",
            serde_json::to_string_pretty(&self.open_conflicts()?)?,
        )?;
        Ok(written)
    }
}
