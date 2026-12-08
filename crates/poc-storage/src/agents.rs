use crate::db::{parse_time, Storage};
use crate::error::{Result, StorageError};
use chrono::{DateTime, Utc};
use poc_core::ids::ProjectId;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSessionStatus {
    Active,
    Ended,
}

impl AgentSessionStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            AgentSessionStatus::Active => "active",
            AgentSessionStatus::Ended => "ended",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "ended" => Some(Self::Ended),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallStatus {
    Ok,
    Denied,
    Error,
    ApprovalPending,
}

impl ToolCallStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ToolCallStatus::Ok => "ok",
            ToolCallStatus::Denied => "denied",
            ToolCallStatus::Error => "error",
            ToolCallStatus::ApprovalPending => "approval_pending",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ok" => Some(Self::Ok),
            "denied" => Some(Self::Denied),
            "error" => Some(Self::Error),
            "approval_pending" => Some(Self::ApprovalPending),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Denied,
    Consumed,
}

impl ApprovalStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ApprovalStatus::Pending => "pending",
            ApprovalStatus::Approved => "approved",
            ApprovalStatus::Denied => "denied",
            ApprovalStatus::Consumed => "consumed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "approved" => Some(Self::Approved),
            "denied" => Some(Self::Denied),
            "consumed" => Some(Self::Consumed),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSession {
    pub id: String,
    pub agent_name: String,
    pub project_id: ProjectId,
    pub allowed_tools: Vec<String>,
    pub status: AgentSessionStatus,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentToolCall {
    pub id: String,
    pub session_id: String,
    pub tool_name: String,
    pub arguments: Value,
    pub result_summary: String,
    pub status: ToolCallStatus,
    pub approval_id: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentApproval {
    pub id: String,
    pub session_id: String,
    pub tool_name: String,
    pub arguments: Value,
    pub status: ApprovalStatus,
    pub decided_by: Option<String>,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
}

const SESSION_COLUMNS: &str =
    "id, agent_name, project_id, allowed_tools, status, started_at, ended_at";
const CALL_COLUMNS: &str =
    "id, session_id, tool_name, arguments, result_summary, status, approval_id, created_at";
const APPROVAL_COLUMNS: &str =
    "id, session_id, tool_name, arguments, status, decided_by, created_at, decided_at";

fn row_to_session(row: &Row<'_>) -> rusqlite::Result<AgentSession> {
    let allowed: String = row.get(3)?;
    let ended: Option<String> = row.get(6)?;
    Ok(AgentSession {
        id: row.get(0)?,
        agent_name: row.get(1)?,
        project_id: ProjectId::new(row.get::<_, String>(2)?).map_err(crate::registry::conv_err)?,
        allowed_tools: serde_json::from_str(&allowed).map_err(crate::registry::conv_err)?,
        status: crate::registry::parse_enum(
            row.get(4)?,
            AgentSessionStatus::parse,
            "agent session status",
        )?,
        started_at: parse_time(&row.get::<_, String>(5)?).map_err(crate::registry::conv_err)?,
        ended_at: match ended {
            Some(value) => Some(parse_time(&value).map_err(crate::registry::conv_err)?),
            None => None,
        },
    })
}

fn row_to_call(row: &Row<'_>) -> rusqlite::Result<AgentToolCall> {
    let arguments: String = row.get(3)?;
    Ok(AgentToolCall {
        id: row.get(0)?,
        session_id: row.get(1)?,
        tool_name: row.get(2)?,
        arguments: serde_json::from_str(&arguments).map_err(crate::registry::conv_err)?,
        result_summary: row.get(4)?,
        status: crate::registry::parse_enum(
            row.get(5)?,
            ToolCallStatus::parse,
            "tool call status",
        )?,
        approval_id: row.get(6)?,
        created_at: parse_time(&row.get::<_, String>(7)?).map_err(crate::registry::conv_err)?,
    })
}

fn row_to_approval(row: &Row<'_>) -> rusqlite::Result<AgentApproval> {
    let arguments: String = row.get(3)?;
    let decided: Option<String> = row.get(7)?;
    Ok(AgentApproval {
        id: row.get(0)?,
        session_id: row.get(1)?,
        tool_name: row.get(2)?,
        arguments: serde_json::from_str(&arguments).map_err(crate::registry::conv_err)?,
        status: crate::registry::parse_enum(row.get(4)?, ApprovalStatus::parse, "approval status")?,
        decided_by: row.get(5)?,
        created_at: parse_time(&row.get::<_, String>(6)?).map_err(crate::registry::conv_err)?,
        decided_at: match decided {
            Some(value) => Some(parse_time(&value).map_err(crate::registry::conv_err)?),
            None => None,
        },
    })
}

impl Storage {
    pub fn create_agent_session(
        &self,
        agent_name: &str,
        project_id: &ProjectId,
        allowed_tools: &[String],
    ) -> Result<AgentSession> {
        let conn = self.conn()?;
        let session = AgentSession {
            id: format!("agt-{}", uuid::Uuid::new_v4().simple()),
            agent_name: agent_name.to_string(),
            project_id: project_id.clone(),
            allowed_tools: allowed_tools.to_vec(),
            status: AgentSessionStatus::Active,
            started_at: Utc::now(),
            ended_at: None,
        };
        conn.execute(
            "INSERT INTO agent_sessions
                (id, agent_name, project_id, allowed_tools, status, started_at, ended_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
            params![
                session.id,
                session.agent_name,
                session.project_id.as_str(),
                serde_json::to_string(&session.allowed_tools)?,
                session.status.as_str(),
                session.started_at.to_rfc3339()
            ],
        )?;
        Ok(session)
    }

    pub fn end_agent_session(&self, id: &str) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "UPDATE agent_sessions SET status = 'ended', ended_at = ?2
             WHERE id = ?1 AND status = 'active'",
            params![id, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn get_agent_session(&self, id: &str) -> Result<Option<AgentSession>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!("SELECT {SESSION_COLUMNS} FROM agent_sessions WHERE id = ?1"),
                [id],
                row_to_session,
            )
            .optional()?)
    }

    pub fn list_agent_sessions(&self, limit: usize) -> Result<Vec<AgentSession>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {SESSION_COLUMNS} FROM agent_sessions ORDER BY started_at DESC LIMIT ?1"
        ))?;
        let sessions = stmt
            .query_map([limit as i64], row_to_session)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(sessions)
    }

    pub fn record_agent_tool_call(
        &self,
        session_id: &str,
        tool_name: &str,
        arguments: &Value,
        status: ToolCallStatus,
        result_summary: &str,
        approval_id: Option<&str>,
    ) -> Result<AgentToolCall> {
        let conn = self.conn()?;
        let call = AgentToolCall {
            id: format!("call-{}", uuid::Uuid::new_v4().simple()),
            session_id: session_id.to_string(),
            tool_name: tool_name.to_string(),
            arguments: arguments.clone(),
            result_summary: result_summary.chars().take(2000).collect(),
            status,
            approval_id: approval_id.map(|id| id.to_string()),
            created_at: Utc::now(),
        };
        conn.execute(
            "INSERT INTO agent_tool_calls
                (id, session_id, tool_name, arguments, result_summary, status, approval_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                call.id,
                call.session_id,
                call.tool_name,
                serde_json::to_string(&call.arguments)?,
                call.result_summary,
                call.status.as_str(),
                call.approval_id,
                call.created_at.to_rfc3339()
            ],
        )?;
        Ok(call)
    }

    pub fn list_agent_tool_calls(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<AgentToolCall>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {CALL_COLUMNS} FROM agent_tool_calls
             WHERE session_id = ?1 ORDER BY created_at DESC LIMIT ?2"
        ))?;
        let calls = stmt
            .query_map(params![session_id, limit as i64], row_to_call)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(calls)
    }

    /// Reuses an existing pending approval for the same session and tool.
    pub fn create_or_get_pending_approval(
        &self,
        session_id: &str,
        tool_name: &str,
        arguments: &Value,
    ) -> Result<AgentApproval> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let existing: Option<AgentApproval> = tx
            .query_row(
                &format!(
                    "SELECT {APPROVAL_COLUMNS} FROM agent_approvals
                     WHERE session_id = ?1 AND tool_name = ?2 AND status = 'pending'
                     ORDER BY created_at DESC LIMIT 1"
                ),
                params![session_id, tool_name],
                row_to_approval,
            )
            .optional()?;
        if let Some(approval) = existing {
            tx.commit()?;
            return Ok(approval);
        }
        let approval = AgentApproval {
            id: format!("apr-{}", uuid::Uuid::new_v4().simple()),
            session_id: session_id.to_string(),
            tool_name: tool_name.to_string(),
            arguments: arguments.clone(),
            status: ApprovalStatus::Pending,
            decided_by: None,
            created_at: Utc::now(),
            decided_at: None,
        };
        tx.execute(
            "INSERT INTO agent_approvals
                (id, session_id, tool_name, arguments, status, decided_by, created_at, decided_at)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, NULL)",
            params![
                approval.id,
                approval.session_id,
                approval.tool_name,
                serde_json::to_string(&approval.arguments)?,
                approval.status.as_str(),
                approval.created_at.to_rfc3339()
            ],
        )?;
        tx.commit()?;
        Ok(approval)
    }

    /// The oldest approved (not yet consumed) approval for a session + tool.
    pub fn approved_approval(
        &self,
        session_id: &str,
        tool_name: &str,
    ) -> Result<Option<AgentApproval>> {
        let conn = self.conn()?;
        Ok(conn
            .query_row(
                &format!(
                    "SELECT {APPROVAL_COLUMNS} FROM agent_approvals
                     WHERE session_id = ?1 AND tool_name = ?2 AND status = 'approved'
                     ORDER BY created_at LIMIT 1"
                ),
                params![session_id, tool_name],
                row_to_approval,
            )
            .optional()?)
    }

    pub fn consume_approval(&self, id: &str) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "UPDATE agent_approvals SET status = 'consumed' WHERE id = ?1 AND status = 'approved'",
            [id],
        )?;
        Ok(())
    }

    pub fn list_agent_approvals(
        &self,
        status: Option<ApprovalStatus>,
        limit: usize,
    ) -> Result<Vec<AgentApproval>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {APPROVAL_COLUMNS} FROM agent_approvals
             WHERE (?1 IS NULL OR status = ?1)
             ORDER BY created_at DESC LIMIT ?2"
        ))?;
        let approvals = stmt
            .query_map(
                params![status.map(|status| status.as_str()), limit as i64],
                row_to_approval,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(approvals)
    }

    pub fn decide_agent_approval(
        &self,
        id: &str,
        approve: bool,
        decided_by: &str,
    ) -> Result<ApprovalStatus> {
        let conn = self.conn()?;
        let status = if approve {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Denied
        };
        let changed = conn.execute(
            "UPDATE agent_approvals
             SET status = ?2, decided_by = ?3, decided_at = ?4
             WHERE id = ?1 AND status = 'pending'",
            params![id, status.as_str(), decided_by, Utc::now().to_rfc3339()],
        )?;
        if changed == 0 {
            return Err(StorageError::InvalidState(format!(
                "approval {id} is not pending"
            )));
        }
        Ok(status)
    }

    pub fn pending_approval_count(&self) -> Result<i64> {
        let conn = self.conn()?;
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM agent_approvals WHERE status = 'pending'",
            [],
            |row| row.get(0),
        )?)
    }
}
