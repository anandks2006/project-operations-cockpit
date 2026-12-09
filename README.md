# Project Operations Cockpit

A private, local-first operations cockpit for two developers supervising ~40 independent
student software projects. Built to the product requirements in
`project_operations_cockpit_prd.md`.

The product was developed against two PRDs: `project_operations_cockpit_prd.md` (the baseline)
and `rivet_revised_prd_v2.md` (the Rivet revision and its added identity, broker, browser-profile,
and provider requirements). The current implementation is well beyond the initial foundation;
the summary below separates locally implemented work from real-provider and pilot validation.

## PRD progress

Status checked **2026-12-09** against both PRDs, the implementation notes, and the current
repository. “Implemented” means code and local tests/protocol checks exist; it does not imply a
live external-service test or a two-operator pilot.

| PRD area | Current status |
| --- | --- |
| Operations dashboard, student/project registry and CSV intake, activity and handoff, attention queue | **Implemented and tested locally** |
| Project workspaces, safe Git workflows, terminal, repository/PR/issue views | **Implemented**; broker credential flow is implemented, live GitHub behavior still needs validation |
| Requirements/PRD traceability, deterministic checks, jobs, search, MCP, reports and exports | **Implemented and locally tested**; MCP can create an approved private repository for a project's verified student |
| Local authentication, permissions, audit trail, backup/restore and diagnostics | **Implemented and locally tested**; deployment and recovery procedures still need a pilot |
| Offline event journal, conflict handling, file/HTTP sync, relay protocol and automatic relay-to-peer fallback | **Implemented and protocol-tested**; live Tailscale and Cloudflare deployments are unverified |
| Revision 2 student identity, device attribution and authorization broker | **Implemented locally**; broker API/Settings and one-time Git credential helper exist; end-to-end GitHub account validation remains |
| Per-student WebView2 browser profiles | **Implemented at the launch/navigation boundary**; manual sign-in persistence, profile switching, and process-release checks remain to be verified on the target machine |
| Separate provider health reporting | **Implemented and locally tested**; configured providers are not thereby live-validated |
| Production readiness and two-operator pilot | **Not yet demonstrated** |

### Current UI

The operator interface uses a dark-first operations desk with graphite and navy surfaces, clear
text contrast, and distinct coral actions and status colors. The same dark treatment carries through
search, forms, tables, tabs, dialogs, and the embedded terminal. A persistent navigation rail,
scan-friendly project and student lists, and a concise project context header keep the main work visible. Student
creation, CSV intake, and project creation stay behind expandable panels. Operators can use their own
display names throughout project ownership, review, activity, and GitHub identity assignment.

The UI is served from the same local application. On Windows, run `start.bat` to build if needed,
start the server, and open the current interface in the default browser.

### Remaining release gates

- Exercise GitHub authorization and brokered clone/fetch/pull/push with a dedicated test account.
- Run the WebView2 sign-in, persistence, student-switching, and process-cleanup smoke checks on the pilot PC.
- Validate Tailscale and Cloudflare against live deployments, including provider-outage behavior.
- Back up and verify the operational database before applying the newer schema; check the local `.data` database version before migration.
- Run a two-operator pilot and reconcile these results with the dated status notes.

For detailed evidence and limitations, see [the baseline implementation status](docs/IMPLEMENTATION_STATUS.md),
[the Revision 2 plan](docs/RIVET_REVISION_2_PLAN.md), and [browser-profile notes](docs/BROWSER_PROFILES.md).

## Quick start (Windows)

```powershell
cargo build --release

# Local data lives outside the repo by default (%APPDATA%\ProjectOperationsCockpit)
.\target\release\poc.exe init
.\target\release\poc.exe seed      # optional demo records
.\target\release\poc.exe serve     # http://127.0.0.1:8787
```

Use an explicit data directory for experiments:

```powershell
.\target\release\poc.exe --data-dir .\data init
.\target\release\poc.exe --data-dir .\data seed
.\target\release\poc.exe --data-dir .\data serve --port 8787
```

The server binds to `127.0.0.1` only.

### Start by double-clicking (Windows)

Double-click [`start.bat`](start.bat). It builds the release app on the first run if needed,
starts the local server, waits until it is ready, then opens the cockpit in your default
browser at `http://127.0.0.1:8787`. The server console stays minimized while it runs. The
first build requires Rust/Cargo to be installed.

The cockpit and broker use Windows Credential Manager, Apple Keychain, or a
running Secret Service on Linux and supported BSD systems. Builds prior to this
change used keyring's mock backend. Re-enter integration tokens and repeat
student GitHub authorization if the broker reports missing credentials after
upgrading. The existing SQLite database requires no migration for this change.

## Commands

| Command | Purpose |
| --- | --- |
| `poc init` | Create the SQLite database and apply migrations |
| `poc seed` | Load demo records when the registry is empty |
| `poc serve [--port 8787]` | Start the local UI + JSON API |
| `poc check` | SQLite integrity check and schema version |
| `poc backup [path]` | Create and verify a backup |
| `poc export [path]` | Export the operational dataset as JSON |
| `poc diagnostics [path]` | Redacted diagnostic report |
| `poc sync --dir <peer-dir> --peer <name>` | Exchange journaled events with a peer |
| `poc sync-http --url <url> --peer <name>` | Exchange events with a peer over HTTP (Tailscale-ready) |
| `poc sync-relay --url <ws-url> --peer <name>` | Exchange events through a WebSocket relay (Cloudflare-ready) |
| `poc sync-token` | Print this replica's peer synchronization token |
| `poc mcp --project <id> [--allow tool,...]` | Serve project-scoped MCP tools on stdio for an agent |
| `poc launch --project <id> [--no-start]` | Prepare (and start) OpenCode in the project workspace |
| `poc readiness` | Run the local pilot-readiness gate |

## First run

The UI asks each operator to set an individual password and display name on first use (the two
accounts start with labels “Operator A” and “Operator B”). Existing users can change their name
in **Settings → Your operator account**. Passwords are Argon2id-hashed locally; sessions are
HttpOnly cookies. There is no shared login and no password recovery.

## Server configuration

Non-secret values can also be set in **Settings → Integration configuration**, and secrets can be
pasted there (they are stored in the OS credential store and never shown again).

| Variable | Purpose |
| --- | --- |
| `POC_DATA_DIR` | Override the data directory |
| `POC_GITHUB_CLIENT_ID` / `POC_GITHUB_CLIENT_SECRET` | GitHub OAuth device-flow authorization (also settable in Settings) |
| `POC_EDITOR` | External editor command for “Open in editor” (also settable in Settings) |
| `POC_SHELL` | Shell for terminal sessions (default: PowerShell on Windows, `$SHELL` elsewhere) |
| `POC_PEER_TOKEN` | Peer token for `sync-http` (or pass `--token`; also stored in Settings) |
| `POC_RELAY_TOKEN` | Relay token for `sync-relay` (or pass `--token`; also stored in Settings) |

`poc serve` also runs the background check sweep (every 15 min by default) and the durable
GitHub job worker (every 30 s).

## Connecting GitHub

The cockpit stores GitHub identity *metadata* in its database and the token only in the OS
credential store (Windows Credential Manager / Keychain / Secret Service):

```powershell
# 1. In the app: Settings -> register identity metadata with a credential reference,
#    e.g. "github-identity-a".
# 2. Authorize with GitHub's OAuth device flow (needs a GitHub OAuth app client id):
$env:POC_GITHUB_CLIENT_ID = "your-oauth-app-client-id"
.\target\release\poc.exe identity connect --ref github-identity-a
# ...or use Settings -> "Authorize with GitHub" in the app while serve is running.

# Or store an existing token directly (never touches SQLite or the UI):
.\target\release\poc.exe identity set-token --ref github-identity-a

.\target\release\poc.exe identity list

# 3. Restart serve; the project Repository / Pull requests / Issues tabs use it.
.\target\release\poc.exe serve
```

The client is read-only, uses ETag caching, tracks primary/secondary rate limits separately from
credential failures, and never logs the token.

## Tests

```powershell
cargo test --workspace
```

Coverage: domain rules, permission boundaries, event idempotency/ordering/conflicts, SQLite
migrations and repositories, FTS search, backup/restore, Git safety checks, GitHub REST parsing,
ETag caching, rate-limit classification, credential redaction, workspace isolation, and HTTP API
workflows (registry, verification guard, Git, checks, reports, GitHub views).

## Layout

```
crates/
  poc-core/      Domain types, event envelope, permissions, redaction (no I/O)
  poc-storage/   SQLite migrations, repositories, journal, search, backup
  poc-adapters/  GitHub, Git, credential store, workspace isolation
  poc-app/       Axum API, embedded operator UI, MCP gateway, CLI (`poc`)
docs/            Architecture, event protocol, MCP clients, implementation status
```

See [docs/MCP_CLIENTS.md](docs/MCP_CLIENTS.md) for connecting the MCP gateway to Claude
Code, Codex, OpenCode, Cursor, Windsurf, Gemini CLI, or another agent.

## Principles enforced in code

- **Merged ≠ verified.** A requirement can only become `verified` with a recorded verification
  record; an agent can never verify or merge one.
- **Explicit attribution.** Every action carries an operator, automation, or agent actor.
- **Project isolation.** Workspace paths may not overlap; Git commits refuse the wrong identity;
  pushes verify the remote URL.
- **Secrets stay out.** Only references to the OS credential store are stored; redaction is
  applied to diagnostics and is tested.
- **Explicit conflicts.** Concurrent edits at the same entity version produce a visible conflict
  for manual resolution, never silent last-write-wins.
- **Local-first.** Every core feature works against local SQLite; synchronization is an adapter.
