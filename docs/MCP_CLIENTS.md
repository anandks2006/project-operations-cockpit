# Connecting the MCP gateway to coding agents

The cockpit's MCP server is a standard **stdio JSON-RPC 2.0** server, so it works
with any MCP-capable client. Only the client's configuration file differs.

Generate a ready-to-paste snippet for your project:

```powershell
poc mcp-config --project proj-compiler --agent claude   # or codex, opencode, cursor, gemini, generic
```

The snippet contains the absolute path to `poc.exe`, the data directory, the
project id, and the full tool allowlist. Mutating tools still require an
operator approval inside the cockpit.

## Claude Code

Project file `.mcp.json` (or paste the output of `--agent claude`):

```json
{
  "mcpServers": {
    "poc": {
      "command": "C:\\path\\to\\poc.exe",
      "args": ["--data-dir", "C:\\data", "mcp", "--project", "proj-compiler", "--agent", "claude", "--allow", "..."]
    }
  }
}
```

Equivalent CLI:

```powershell
claude mcp add poc -- "C:\path\to\poc.exe" --data-dir "C:\data" mcp --project proj-compiler --agent claude --allow "..."
```

## Codex CLI

`~/.codex/config.toml` (or `--agent codex`):

```toml
[mcp_servers.poc]
command = 'C:\path\to\poc.exe'
args = [
  '--data-dir', 'C:\data',
  'mcp',
  '--project', 'proj-compiler',
  '--agent', 'codex',
  '--allow', '...',
]
```

## OpenCode

`opencode.json` in the project (or `--agent opencode`):

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "poc": {
        "type": "local",
        "command": ["C:\\path\\to\\poc.exe", "--data-dir", "C:\\data", "mcp", "--project", "proj-compiler", "--agent", "opencode", "--allow", "..."],
        "protocol": "legacy"
      }
    }
  }
}
```

`poc launch --project <id>` prepares this automatically in the project workspace
and starts OpenCode there.

To start from a student instead of a project ID:

```sh
poc launch --student student-024
poc launch --student "Asha Rao" --project proj-compiler
```

Use an exact student name or ID. When more than one project is linked, pass
the project ID from the list printed by the launcher. The selected project
must already have a local workspace. Each launch starts a fresh OpenCode
session and binds its MCP server to that single project. For other agent
clients, open the selected workspace and use their project-scoped MCP
configuration. In-app slash commands depend on the agent client.

The WebView2 profile is selected in Rivet. Its saved GitHub website session
stays on the operator's device. Agent workspace selection does not move
browser credentials between projects or devices.

## Google Antigravity (IDE / App / CLI)

Antigravity uses `mcp_config.json` with the standard `mcpServers` map:

- Global: `~/.gemini/config/mcp_config.json` (Windows: `%USERPROFILE%\.gemini\config\mcp_config.json`)
- Workspace: `.agents/mcp_config.json`
- Or manage it under **Customizations → Installed → MCP Servers** in the App/IDE.

`poc mcp-config --project <id> --agent antigravity` emits the entry including an
`enabledTools` allowlist:

```json
{
  "mcpServers": {
    "poc": {
      "command": "C:\\path\\to\\poc.exe",
      "args": ["--data-dir", "C:\\data", "mcp", "--project", "proj-compiler", "--agent", "antigravity", "--allow", "..."],
      "enabledTools": ["project_context", "list_requirements", "..."]
    }
  }
}
```

## Cursor / Windsurf / Gemini CLI / other JSON clients
These use the `mcpServers` shape:

- Cursor: `.cursor/mcp.json`
- Windsurf: `~/.codeium/windsurf/mcp_config.json`
- Gemini CLI: `~/.gemini/settings.json`

```json
{
  "mcpServers": {
    "poc": {
      "command": "C:\\path\\to\\poc.exe",
      "args": ["--data-dir", "C:\\data", "mcp", "--project", "proj-compiler", "--agent", "generic", "--allow", "..."]
    }
  }
}
```

For any other client, use `--agent generic` and paste the `mcpServers` object into
its MCP configuration.

## Compatibility notes

- Protocol revisions negotiated: `2024-11-05`, `2025-03-26`, `2025-06-18`,
  `2025-11-25`. Unknown requested revisions fall back to the latest supported.
- JSON-RPC batches (used by older clients) are accepted.
- Only the `tools` capability is advertised; `initialize`, `tools/list`,
  `tools/call`, `ping`, and notifications are handled.
- The server is project-scoped by construction. It never accepts a project id
  from a tool argument.
- Identity switching (`switch_github_identity`) changes the GitHub account for
  GitHub tools unless a repository is pinned. It does not change the local
  workspace or the agent's working directory; use `poc launch` or start the
  agent in the desired workspace for that.
- Every tool call is recorded in the cockpit with the agent session, redacted
  arguments, and result summary.

Client-specific configs other than OpenCode have not been executed against
their real clients in this environment; the server side is validated by
protocol tests (`initialize` negotiation, batches, notifications, tool calls).
