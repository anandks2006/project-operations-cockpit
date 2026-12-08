//! Project-scoped PTY terminal sessions.
//!
//! Each session runs a real shell in the project workspace. Output is streamed
//! to attached WebSocket clients and written to a per-session log for
//! diagnostics. Terminals are isolated by project workspace, and the active
//! project is part of every session record.

use chrono::{DateTime, Utc};
use poc_core::ids::ProjectId;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use thiserror::Error;
use tokio::sync::broadcast;

#[derive(Debug, Error)]
pub enum TerminalError {
    #[error("terminal session not found: {0}")]
    NotFound(String),
    #[error("terminal io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("terminal subsystem error: {0}")]
    Pty(String),
    #[error("workspace directory does not exist: {0}")]
    MissingDirectory(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TerminalSessionInfo {
    pub id: String,
    pub project_id: ProjectId,
    pub label: String,
    pub created_at: DateTime<Utc>,
    pub working_directory: String,
    pub alive: bool,
}

struct TerminalSession {
    info: TerminalSessionInfo,
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    output: broadcast::Sender<Vec<u8>>,
}

fn default_shell() -> (String, Vec<&'static str>) {
    if let Ok(shell) = std::env::var("POC_SHELL") {
        return (shell, Vec::new());
    }
    #[cfg(windows)]
    {
        ("powershell.exe".to_string(), vec!["-NoLogo"])
    }
    #[cfg(not(windows))]
    {
        (
            std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string()),
            Vec::new(),
        )
    }
}

/// Owns all live PTY sessions for this application instance.
pub struct TerminalManager {
    sessions: Mutex<HashMap<String, TerminalSession>>,
    log_dir: PathBuf,
    counter: AtomicU64,
}

impl TerminalManager {
    pub fn new(log_dir: PathBuf) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            log_dir,
            counter: AtomicU64::new(0),
        }
    }

    /// Starts a shell in `working_directory` (the project's isolated
    /// workspace). The caller must validate project ownership first.
    pub fn create(
        &self,
        project_id: ProjectId,
        label: Option<String>,
        working_directory: &Path,
    ) -> Result<TerminalSessionInfo, TerminalError> {
        if !working_directory.is_dir() {
            return Err(TerminalError::MissingDirectory(
                working_directory.display().to_string(),
            ));
        }

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 24,
                cols: 100,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| TerminalError::Pty(error.to_string()))?;

        let (program, args) = default_shell();
        let mut command = CommandBuilder::new(program);
        for arg in args {
            command.arg(arg);
        }
        command.cwd(working_directory);

        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| TerminalError::Pty(error.to_string()))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| TerminalError::Pty(error.to_string()))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|error| TerminalError::Pty(error.to_string()))?;
        let master = pair.master;

        let id = format!("term-{}", uuid::Uuid::new_v4().simple());
        let label = label.unwrap_or_else(|| {
            format!(
                "Terminal {}",
                self.counter.fetch_add(1, Ordering::SeqCst) + 1
            )
        });
        let (output, _) = broadcast::channel(2048);

        std::fs::create_dir_all(&self.log_dir)?;
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.log_dir.join(format!("{id}.log")))?;
        let thread_output = output.clone();
        std::thread::Builder::new()
            .name(format!("pty-{id}"))
            .spawn(move || {
                let mut buffer = [0u8; 8192];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => {
                            let chunk = buffer[..read].to_vec();
                            let _ = log.write_all(&chunk);
                            let _ = log.flush();
                            let _ = thread_output.send(chunk);
                        }
                    }
                }
            })?;

        let info = TerminalSessionInfo {
            id: id.clone(),
            project_id,
            label,
            created_at: Utc::now(),
            working_directory: working_directory.display().to_string(),
            alive: true,
        };
        self.sessions.lock().expect("terminal lock").insert(
            id,
            TerminalSession {
                info: info.clone(),
                writer,
                master,
                child,
                output,
            },
        );
        Ok(info)
    }

    pub fn list(&self, project_id: Option<&ProjectId>) -> Vec<TerminalSessionInfo> {
        let mut sessions = self.sessions.lock().expect("terminal lock");
        let mut infos: Vec<TerminalSessionInfo> = sessions
            .values_mut()
            .filter(|session| {
                project_id
                    .map(|project| &session.info.project_id == project)
                    .unwrap_or(true)
            })
            .map(|session| {
                session.info.alive = session.child.try_wait().ok().flatten().is_none();
                session.info.clone()
            })
            .collect();
        infos.sort_by_key(|info| info.created_at);
        infos
    }

    pub fn session(&self, session_id: &str) -> Result<TerminalSessionInfo, TerminalError> {
        let mut sessions = self.sessions.lock().expect("terminal lock");
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| TerminalError::NotFound(session_id.to_string()))?;
        session.info.alive = session.child.try_wait().ok().flatten().is_none();
        Ok(session.info.clone())
    }

    pub fn subscribe(&self, session_id: &str) -> Option<broadcast::Receiver<Vec<u8>>> {
        self.sessions
            .lock()
            .expect("terminal lock")
            .get(session_id)
            .map(|session| session.output.subscribe())
    }

    pub fn write(&self, session_id: &str, data: &[u8]) -> Result<(), TerminalError> {
        let mut sessions = self.sessions.lock().expect("terminal lock");
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| TerminalError::NotFound(session_id.to_string()))?;
        session.writer.write_all(data)?;
        session.writer.flush()?;
        Ok(())
    }

    pub fn resize(&self, session_id: &str, cols: u16, rows: u16) -> Result<(), TerminalError> {
        let sessions = self.sessions.lock().expect("terminal lock");
        let session = sessions
            .get(session_id)
            .ok_or_else(|| TerminalError::NotFound(session_id.to_string()))?;
        session
            .master
            .resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| TerminalError::Pty(error.to_string()))?;
        Ok(())
    }

    /// Kills the shell and drops the session.
    pub fn terminate(&self, session_id: &str) -> Result<(), TerminalError> {
        let mut session = {
            let mut sessions = self.sessions.lock().expect("terminal lock");
            sessions
                .remove(session_id)
                .ok_or_else(|| TerminalError::NotFound(session_id.to_string()))?
        };
        let _ = session.child.kill();
        Ok(())
    }

    pub fn terminate_project(&self, project_id: &ProjectId) {
        let ids: Vec<String> = {
            let sessions = self.sessions.lock().expect("terminal lock");
            sessions
                .values()
                .filter(|session| &session.info.project_id == project_id)
                .map(|session| session.info.id.clone())
                .collect()
        };
        for id in ids {
            let _ = self.terminate(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn pty_session_executes_in_the_workspace_and_is_terminable() {
        let directory = tempfile::tempdir().unwrap();
        let manager = TerminalManager::new(directory.path().join("logs"));
        let project_id = ProjectId::new("proj-1").unwrap();
        let info = manager
            .create(
                project_id.clone(),
                Some("test shell".to_string()),
                directory.path(),
            )
            .unwrap();
        assert_eq!(info.label, "test shell");
        assert!(info.alive);
        assert_eq!(manager.list(Some(&project_id)).len(), 1);

        // The PTY runs a real shell in the workspace directory.
        manager
            .write(&info.id, b"echo done > cockpit-marker.txt\r\n")
            .unwrap();
        let marker = directory.path().join("cockpit-marker.txt");
        for _ in 0..100 {
            if marker.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(marker.exists(), "shell command did not run in workspace");

        // Output is observable through the broadcast stream.
        let mut output = manager.subscribe(&info.id).unwrap();
        manager.write(&info.id, b"echo cockpit-output\r\n").unwrap();
        let mut collected = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_secs(1), output.recv()).await {
                Ok(Ok(chunk)) => {
                    collected.extend(chunk);
                    if String::from_utf8_lossy(&collected).contains("cockpit-output") {
                        break;
                    }
                }
                _ => break,
            }
        }
        assert!(String::from_utf8_lossy(&collected).contains("cockpit-output"));

        manager.terminate(&info.id).unwrap();
        assert!(manager.list(None).is_empty());
        assert!(manager.write(&info.id, b"x").is_err());
    }

    #[test]
    fn missing_workspace_directories_are_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let manager = TerminalManager::new(directory.path().join("logs"));
        let error = manager
            .create(
                ProjectId::new("proj-1").unwrap(),
                None,
                &directory.path().join("missing"),
            )
            .unwrap_err();
        assert!(matches!(error, TerminalError::MissingDirectory(_)));
    }
}
