# Architecture

## Shape

```
                ┌──────────────────────────────────────────────┐
                │               poc-app (binary `poc`)         │
                │  Axum JSON API + embedded operator UI + CLI  │
                └───────────────┬──────────────────────────────┘
                                │
        ┌───────────────────────┼──────────────────────────────┐
        │                       │                              │
┌───────▼────────┐   ┌──────────▼─────────┐        ┌───────────▼─────────┐
│  poc-adapters  │   │    poc-storage     │        │      poc-core       │
│ GitHub adapter │   │ SQLite + migrations│        │ domain vocabulary   │
│ Git engine     │   │ repositories       │        │ event envelope      │
│ credential store│  │ event journal      │        │ permissions         │
│ workspace guard │  │ FTS5 search        │        │ redaction           │
└────────────────┘   │ backup / export    │        └─────────────────────┘
                     └──────────┬─────────┘
                                │
                     ┌──────────▼─────────┐
                     │  cockpit.sqlite3   │
                     │  (local replica)   │
                     └────────────────────┘
```

`poc-core` has no I/O and no UI. `poc-storage` owns persistence. `poc-adapters` isolates every
external system behind an interface. `poc-app` is the only crate that knows about HTTP or HTML.

## Technology choices

| Area | Choice | Rationale |
| --- | --- | --- |
| Core | Rust | PRD preference; single binary, strong types |
| Persistence | SQLite (bundled via rusqlite) | Local-first, zero server, FTS5 available |
| Search | SQLite FTS5 | PRD-suggested initial search |
| API | Axum on Tokio | Local in-process service boundary |
| UI | Embedded HTML/CSS/vanilla JS served by Axum | No CDN, no build step, works offline |
| Git | CLI `git` behind `GitEngine` trait | Interface allows `git2`/`gix` later without product changes |
| Credentials | `keyring` (Windows Credential Manager / Keychain / Secret Service) | OS-protected secret storage |
| Sync transport | Peer-directory JSONL adapter | Provider-independent proof of concept; replace with Tailscale/Cloudflare adapters |

## Persistence model

One SQLite database per operator machine (`cockpit.sqlite3`), WAL where supported, foreign keys
on. Migrations are versioned and applied transactionally in `poc-storage/src/migrations.rs`.
Never edit an applied migration; add a new one.

Main tables:

- Registry: `students`, `projects`, `project_students`, `repositories`, `milestones`,
  `github_identities`, `workspaces`
- Traceability: `requirements`, `requirement_links`, `requirement_history`,
  `verification_records`, `prd_versions`
- Operations: `action_items`, `handoff_notes`, `activity_events`, `check_definitions`,
  `check_runs`
- Security: `operator_accounts`, `sessions`
- Synchronization: `event_outbox`, `event_inbox`, `event_pending`, `entity_versions`,
  `sync_state`, `sync_conflicts`, `sync_dirty`, `github_jobs`
- Configuration: `app_settings`
- Search: `search_index` (FTS5)

## Read and write paths

- API handlers call `Storage` methods. Each mutation runs in a SQLite transaction and writes an
  activity record with the acting actor.
- After a mutation, the API records an event in the outbox (`EventEnvelope` with an entity
  snapshot payload). The journal assigns the next entity version.
- Incoming peer events are applied through `Storage::apply_incoming_event`, which checks
  duplicates, enforces per-entity versions, queues out-of-order events, and records conflicts.

## Security boundaries

- `Secret` has no `Serialize` implementation and a redacted `Debug`; only the credential store
  and authenticated requests can call `expose()`.
- Project records store credential *references*, never tokens.
- The API accepts identity metadata only; a request containing a token field is rejected.
- Workspace paths are validated for overlap before persistence.
- Git operations verify author identity before commits and remote URL before pushes.
- Destructive Git operations require a `ConfirmedOperation` with an operator and reason.
- AI agents are denied verification, destructive Git, credential management, settings, and
  approval capabilities regardless of their allowlist.
- Diagnostics contain counts and health information only; secrets are redacted.
- The local UI binds to `127.0.0.1`. Operator attribution currently comes from an
  `X-Operator-Id` header (see limitations).

## Failure behaviour

- SQLite operations return typed `StorageError` values; the API maps them to 400/404/409/500.
- Rate limits are classified separately from authentication/authorization failures and are
  retryable with bounded exponential backoff and jitter.
- The event journal never silently drops a committed outbox event; events are retained until
  marked synced.
- A backup is reported successful only after it is opened, integrity-checked, and matched to the
  current schema version. Restore is tested into a separate location.
