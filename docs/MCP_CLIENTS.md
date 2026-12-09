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

## Create a repository for a project student

Use `create_student_repository` with a `name` and optional `description`. The
tool is bound to the MCP session's project, which must have exactly one active
linked student with a verified GitHub account ID. Rivet asks an operator to
approve the exact arguments before sending the request. It creates a private,
initialized GitHub repository using that student's broker-held authorization,
checks the returned immutable account ID, and then links the repository to the
project. The owner and student cannot be selected through tool arguments.

The approving operator must have a broker token configured, and the student
must have completed GitHub authorization with repository creation access. If
GitHub refuses the OAuth grant (for example, missing `repo` scope), reauthorize
the student before retrying. The MCP result includes the GitHub repository URL.

## Choose a student and client

```sh
poc launch --student student-024 --agent codex
poc launch --student "Asha Rao" --project proj-compiler --agent claude
poc launch --student student-024 --agent opencode
poc launch --student student-024 --agent generic -- my-agent --my-option "value with spaces"
poc launch --student student-024 --agent cursor --no-start
poc mcp-config --student student-024 --agent antigravity
```

Each launch uses the configured local checkout as the child process's working
directory. The Codex CLI, Claude Code, and OpenCode receive a project-scoped
MCP config for that invocation. Custom commands receive the workspace and
project through `RIVET_WORKSPACE` and `RIVET_PROJECT_ID`, plus their config and
the JSON stdio command array through `RIVET_MCP_CONFIG` and
`RIVET_MCP_COMMAND`. A custom client or wrapper must read those values or use
its own MCP configuration. It can use the checkout even without MCP support.

For an IDE or a slash-command integration, use the JSON output from
`launch --no-start --agent <client>` to resolve the workspace and server
command, then pass both to the client using its own session and configuration
APIs. Register native slash commands in the client. An explicit `--agent`
passes configuration through arguments or environment variables.

Use an exact student name or ID. If multiple students have the same name,
use an ID. If the student has multiple active projects, select the project
with `--project`. Rivet keeps the GitHub browser session on the operator's
device.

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
    "poc": {
      "type": "local",
      "command": ["poc", "--data-dir", "C:/data", "mcp", "--project", "proj-compiler", "--agent", "opencode", "--allow", "..."]
    }
  }
}
```

Use `poc launch --student <id-or-name> --agent opencode` to pass this
configuration for a single launch. The older `poc launch` invocation without
`--agent` still prepares the legacy OpenCode workspace configuration.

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

The client launch arguments and environment are tested locally. Live sessions
with installed agent clients are not validated in this environment. The server
is validated by protocol tests (`initialize` negotiation, batches, notifications, tool calls).
