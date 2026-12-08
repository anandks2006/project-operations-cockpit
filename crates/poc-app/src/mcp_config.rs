//! Ready-to-paste MCP client configuration for mainstream coding agents.
//!
//! The MCP server itself is standard stdio JSON-RPC; only the configuration
//! file differs per client.

use crate::launch::MCP_TOOLS;
use poc_core::ids::ProjectId;
use serde_json::json;
use std::path::Path;

pub fn command_parts(
    project_id: &ProjectId,
    data_dir: &Path,
    agent: &str,
) -> Result<Vec<String>, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    Ok(vec![
        executable.display().to_string(),
        "--data-dir".to_string(),
        data_dir.display().to_string(),
        "mcp".to_string(),
        "--project".to_string(),
        project_id.as_str().to_string(),
        "--agent".to_string(),
        agent.to_string(),
        "--allow".to_string(),
        MCP_TOOLS.to_string(),
    ])
}

fn toml_string(value: &str) -> String {
    if value.contains('\'') {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        format!("'{value}'")
    }
}

/// Renders a client-specific snippet.
///
/// - `codex`: `[mcp_servers.poc]` TOML for `~/.codex/config.toml`
/// - `opencode`: `mcp.servers` JSON
/// - everything else (`claude`, `cursor`, `windsurf`, `gemini`, `generic`):
///   the common `mcpServers` JSON shape
pub fn render(agent: &str, project_id: &ProjectId, data_dir: &Path) -> Result<String, String> {
    let parts = command_parts(project_id, data_dir, agent)?;
    let program = parts[0].clone();
    let args = parts[1..].to_vec();
    match agent {
        "codex" => {
            let mut out = String::from("[mcp_servers.poc]\n");
            out.push_str(&format!("command = {}\n", toml_string(&program)));
            out.push_str("args = [\n");
            for arg in &args {
                out.push_str(&format!("  {},\n", toml_string(arg)));
            }
            out.push_str("]\n");
            Ok(out)
        }
        "opencode" => {
            let value = json!({
                "$schema": "https://opencode.ai/config.json",
                "mcp": {
                    "servers": {
                        "poc": {
                            "type": "local",
                            "command": parts,
                            "protocol": "legacy"
                        }
                    }
                }
            });
            serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
        }
        "antigravity" => {
            let enabled_tools: Vec<String> = crate::mcp::tool_catalog()
                .into_iter()
                .map(|tool| tool.name.to_string())
                .collect();
            let value = json!({
                "mcpServers": {
                    "poc": {
                        "command": program,
                        "args": args,
                        "enabledTools": enabled_tools
                    }
                }
            });
            serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
        }
        _ => {
            let value = json!({
                "mcpServers": {
                    "poc": {
                        "command": program,
                        "args": args
                    }
                }
            });
            serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_client_specific_snippets() {
        let project = ProjectId::new("proj-1").unwrap();
        let data_dir = Path::new("C:/data");

        let claude = render("claude", &project, data_dir).unwrap();
        assert!(claude.contains("mcpServers"));
        assert!(claude.contains("proj-1"));
        assert!(claude.contains("\"mcp\""));

        let codex = render("codex", &project, data_dir).unwrap();
        assert!(codex.starts_with("[mcp_servers.poc]"));
        assert!(codex.contains("args = ["));

        let opencode = render("opencode", &project, data_dir).unwrap();
        let value: serde_json::Value = serde_json::from_str(&opencode).unwrap();
        assert_eq!(value["mcp"]["servers"]["poc"]["type"], "local");
        assert_eq!(value["mcp"]["servers"]["poc"]["protocol"], "legacy");

        let antigravity = render("antigravity", &project, data_dir).unwrap();
        let value: serde_json::Value = serde_json::from_str(&antigravity).unwrap();
        assert!(value["mcpServers"]["poc"]["command"].is_string());
        assert!(value["mcpServers"]["poc"]["enabledTools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool == "project_context"));
    }
}
