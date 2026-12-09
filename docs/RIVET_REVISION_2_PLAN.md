# Rivet Revision 2 — implementation plan and WebView2 feasibility

**Date:** 2026-12-09
**Baseline commit:** `5c19bdf` (Project Operations Cockpit before Revision 2)
**Baseline database backup:** `backups/rivet-baseline-v11.sqlite3` (verified; restore matches the original: schema 11, 5 projects, 4 students, 13 requirements, 28 check runs)
**Source PRD:** `rivet_revised_prd_v2.md` (cumulative Revision 2 delta)

This document records the Revision 2 implementation and its remaining validation gates.
The original spike findings and migration/recovery procedures remain useful historical
context; the status sections below describe the current repository.

## Broker transport update

The Git helper now issues an opaque lease for the broker's HTTPS Git endpoint.
The broker requires explicit operator, project, student and repository grants
and retains the upstream student credential. The earlier one-time raw-token
redemption workflow described in the historical plan has been retired. See
[upgrade and Git CLI configuration](BROKER_BACKUP_RECOVERY.md#upgrade-git-transport).
The cockpit routes student GitHub Push and Force Push through the broker.
Student repository views and operator-requested refresh jobs use broker read leases. Live GitHub validation remains open.

## Status taxonomy

Revision 2 requires protocol-level, mock-tested and live-validated behaviour to be
reported separately. This project uses:

- **Implemented + tested** — code exists and automated tests exercise it locally.
- **Protocol-level** — the wire protocol is implemented and tested against an
  in-process or fake peer, but the real provider has not been exercised.
- **Mock-tested** — validated only against the deterministic mock client.
- **Live-validated** — exercised against the real external service with real credentials.
- **Not implemented** / **Blocked** (needs an external account or decision).

## Baseline status (Revision 2 §F regression set)

| Capability | Status |
|---|---|
| Operations dashboard, registry, queue, activity, handoff | Implemented + tested |
| Git operations, identity checks, workspaces, terminal | Implemented + tested (Windows PTY) |
| PRD import/versioning/diff, requirement traceability, verification | Implemented + tested |
| Deterministic checks, scheduler, bulk runs, notifications, reports | Implemented + tested |
| Search, command palette, saved filters | Implemented + tested |
| Backup/restore/diagnostics/readiness | Implemented + tested |
| Event journal, outbox/inbox, conflicts, dirty-marker recovery | Implemented + tested |
| Operator authentication, sessions, project ACLs | Implemented + tested |
| MCP gateway, approvals, agent records | Implemented + tested (stdio) |
| GitHub REST client and views | **Mock-tested**; live GitHub not validated |
| Cloudflare relay client + Worker/DO | **Protocol-level**; not deployed |
| Tailscale peer transport | Implemented; **not live-validated** on a tailnet |
| Embedded WebView browser | Implemented in `poc-browser`; target-PC GUI validation remains |
| Shared authorization broker | Implemented locally; live broker deployment remains |
| Student GitHub identity (immutable account ID, history) | Implemented + tested |
| Operator device identity | Implemented + tested; shown in activity attribution |
| Separate provider health model | Implemented + tested (local statuses; live validation outstanding) |

Baseline test result at the time of this plan: **135 passed, 0 failed**;
`cargo clippy --workspace --all-targets` and `cargo fmt --check` clean.

## Decisions recorded

1. **Broker:** a separate `poc-broker` process for the pilot, hosted on Operator A's
   machine and reachable over Tailscale. It has its own protected credential store and
   audit database. Operators authenticate independently. Brokered operations fail
   closed when it is unavailable. The API is host-portable.
2. **Student GitHub authorization:** GitHub App user authorization for student
   accounts, kept separate from operator identities. The current broker uses GitHub
   App Device Flow, which GitHub supports when enabled in the app registration. The
   provider flow is mock-tested; a live account run remains a release gate. See
   [GitHub App user access tokens](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app)
   and [app registration settings](https://docs.github.com/en/apps/maintaining-github-apps/modifying-a-github-app-registration).
3. **Browser:** embedded WebView2 is the target; external Edge/Chrome profiles are not
   accepted as equivalent. See the spike findings below.
4. **Version control:** Git initialized at `5c19bdf`; local data, secrets, browser
   profiles, backups and build artifacts are excluded.
5. **Audit accuracy:** statuses above are kept separate; Cloudflare and provider
   integrations are not reported as production-verified.
6. **Migration:** additive v12 only, verified on a copy of the v11 database with
   integrity checks and a restore test before touching operational data.

## WebView2 feasibility spike (limited)

**Environment:** Windows 11 (NT 10.0.26300), WebView2 runtime **158.0.4370.61**,
AMD Ryzen 5 5500U, **5.8 GB usable RAM** (8 GB installed, integrated graphics).

**Spike:** `spikes/webview2-spike` (separate workspace) uses `wry 0.58` + `winit 0.30`.
Each instance opens a hidden window and one WebView2 with an isolated profile via
`WebContext::new(Some(<profile-dir>))`, loading `https://github.com`.

**Measured (msedgewebview2 processes, working set):**

| Scenario | Processes | Working set |
|---|---|---|
| One profile, after 12 s | 6 | **561.8 MB** |
| One profile, after 27 s | 6 | **599.7 MB** |
| Two profiles concurrently | 12 | **1130.8 MB** |

Host process (the spike) used ~22 MB; the profile directory grew to ~11.6 MB after one
page load.

**Findings:**

- The WebView2 runtime is installed and wry can point a WebView at a dedicated profile
  directory, which is the isolation primitive Revision 2 needs.
- **There is no sharing between profiles:** two isolated profiles double both process
  count and memory (~565 MB each). Keeping dozens alive is not viable on this hardware;
  even 2–3 concurrent sessions consume 1.1–1.7 GB of 5.8 GB.
- Sessions must therefore be created on demand, one window per student, and fully
  released when closed. This matches Revision 2 §D.5.
- Rivet never needs cookie access: the profile directory is managed as an opaque local
  key, and the WebView handles GitHub sign-in directly.
- **Architecture consequence:** the product UI is a local web app. An embedded
  WebView2 requires a native window alongside it. The recommended shape is a small
  native helper (`wry`) launched per student profile, managed by Rivet, rather than a
  wholesale desktop rewrite. This is a product/architecture compromise that needs
  explicit approval before Phase 2.

**Recommendation:** proceed with WebView2 via a per-student helper window, one at a
time, with strict disposal. If that is not acceptable, the external-browser handoff is
the fallback, but it is a compromise, not an equivalent.

## Revised Phase 1 plan (identity and authorization)

Phase 1 implementation milestones (complete locally; live validation remains):

1. **Schema v12 (additive):**
   `students` gains `github_username`, `github_account_id`, `github_profile_url`,
   `github_authorization_state`, `github_last_checked_at`; new tables for student
   GitHub identity history, operator devices, browser-profile metadata, broker
   authorization references, and broker audit events (local mirror only).
   Acceptance: upgrade a copy of the v11 DB; `PRAGMA integrity_check` is `ok`; all
   counts preserved; restore of the pre-migration backup verified.
2. **Student GitHub identity:** verify a username through the GitHub API, store the
   immutable numeric account ID, keep the username as a mutable display value, and
   record audited account changes. Acceptance: username change does not duplicate or
   detach the student; reassignment requires explicit confirmation.
3. **Device identity:** each operator install gets a stable device ID; events and
   audit records carry operator + device attribution. Acceptance: two replicas produce
   distinguishable attribution after sync.
4. **Broker boundary:** `poc-broker` binary with its own data directory, credential
   namespace, audit DB, and operator authentication (A/B). API is token-authenticated
   per operator and policy-checks `operator → project → student → account → repository`.
   Acceptance: no raw student token reaches an operator client; broker outage fails
   closed; revocation blocks subsequent operations; audit rows identify all six
   dimensions; no secrets in logs/exports/events.
5. **GitHub App user authorization:** broker-hosted callback, client secret only in
   the broker, per-student authorization bound to the verified account ID. Acceptance:
   authorization binds the correct account; reauthorization and revocation audited.
6. **Git transport through the broker:** broker-backed credential helper; no tokens in
   remote URLs, `.git/config`, environment, arguments, history or logs. Acceptance:
   clone/fetch/push against a test repository with a fake broker credential; token
   never appears in any captured output.
7. **Regression:** the existing 135-test baseline stays green.

## Phase 2 (browser) acceptance tests (planned)

- Manual sign-in persists across a Rivet restart for one student profile.
- Switching students never reuses the previous profile (separate processes/dirs).
- Closing the window releases all WebView2 processes (measured).
- No cookie/profile file is read, exported, backed up, synchronized or sent to an agent.
- Browser and API authorization statuses are displayed separately.
- Memory use documented on the 5.8 GB target.

## Phase 3 (synchronization/recovery) acceptance tests (planned)

- Provider health is reported separately for Cloudflare, Tailscale, GitHub, broker and
  local DB; one failure is never mislabelled as another.
- Duplicate, delayed and out-of-order events converge.
- Concurrent edits surface a conflict; no silent last-write-wins.
- No secret or browser-session material appears in any event transport.

## Phase 1 implementation status (current pass)

- **Done and tested:** additive v12 migration (verified on a copy of the v11 backup:
  integrity ok, 37 pre-existing tables unchanged, 4 new tables); student GitHub
  identity with immutable numeric account id, mutable username and audited history
  (reassignment requires explicit confirmation); operator device identity recorded at
  sign-in; `poc-broker` crate with independent operator tokens, full audit trail,
  GitHub App device-flow orchestration, revocation, and one-time two-minute Git
  credential leases.
- **Security pass:** the broker now binds students **only** from authenticated
  `GET /user` after Device Flow; a public username lookup is a candidate that never
  establishes a binding. Authenticated-id mismatch is refused, audited, and the token
  is discarded. Username changes update the login without rebinding. Account
  reassignment is an explicit audited broker action. Repository grants are keyed by
  repository name, immutable repository id, and owner account id. Synchronized event
  envelopes carry the originating device id (optional field, backward compatible).
- **Done and tested since the original plan:** cockpit↔broker HTTP client, Settings
  entries and authorization/status/revocation API; Git credential-helper CLI; device
  attribution in activity; browser-profile metadata API and picker; separate provider
  health; CSV student intake; automatic Cloudflare-to-peer sync fallback.
- **Remaining:** live clone/fetch/pull/push with a dedicated GitHub test account;
  GUI sign-in/persistence and process-count checks on the pilot PC; live GitHub,
  Tailscale and Cloudflare validation.
- **Status honesty:** broker device flow and account verification are mock-tested
  only; no live GitHub authorization was performed. Cloudflare, Tailscale and live
  GitHub remain unvalidated.

## Migration and verification procedure

1. `poc backup` of operational data → verify → restore test into a separate location.
2. Copy the v11 database to a scratch directory.
3. Apply the v12 migration to the copy only.
4. `PRAGMA integrity_check` and table counts vs the original.
5. Open the copy with the new binary and run the regression suite.
6. Only then migrate the operational database (which keeps its backup).

## Broker backup and recovery procedure

Implemented and mock-tested in `poc-broker`; full details and the inconsistent
restore matrix are in `docs/BROKER_BACKUP_RECOVERY.md`.

1. `poc-broker backup` → verified `broker.sqlite3` + `manifest.json`
   (credential references only, no secrets). Back up the OS credential store
   separately.
2. `poc-broker verify-audit` → recompute the hash chain; a tampered or deleted
   row is reported with its id and the command fails.
3. `poc-broker check-credentials` → compare database metadata with the current
   credential store; never repairs.
4. `poc-broker restore-check --backup <dir>` → read-only integrity, audit and
   credential preflight.
5. Only if preflight passes: `poc-broker restore --backup <dir>` preserves the
   previous database and refuses to overwrite on any inconsistency.

`revoke-student` and `disable-operator`/`revoke-operator` are audited and block
subsequent Git leases; tested only against mocks, not a live GitHub provider.

## Phase 2 implementation status (current pass)

- **Done and tested:** `poc-browser` native WebView2 helper with one isolated
  profile directory, GitHub-only navigation, a device-wide single-window lock
  and full process release on close; cockpit browser-profile metadata API
  (`GET/POST .../browser-profile`, `/open`, `/reset`) with one-active-window
  enforcement and no cookie/token access.
- **Done this pass:** broker audit hash chain, verified backup with a
  credential-reference manifest, read-only restore preflight, consistency
  checks, and audited operator/student revocation. Tests cover tampered audit
  rows, deleted middle rows, backup verification, missing credentials, restore
  refusal and revocation blocking leases. Phase 2 now also includes a browser
  picker/status UI on the Students page, Settings controls for the broker URL
  and operator token, operator-confirmed session state (schema v14, metadata
  only), metadata-only `browser_profile` event replication, and a pilot build
  script that places `poc-browser.exe` beside `poc.exe`.
- **Also closed this pass:** device attribution is visible in the activity
  timeline (carried in activity payload metadata, so no extra migration is
  needed), and `GET /api/provider-health` reports local DB, GitHub, broker,
  Tailscale and Cloudflare separately. Configured-but-unvalidated providers are
  explicitly marked `unvalidated`/`live_validated: false`; a broker failure is
  never reported as a Cloudflare or Tailscale failure.
- **Remaining:** manual GUI sign-in/smoke test and process-count measurement on
  the pilot machine; live Git clone/fetch/pull/push through the broker with a
  dedicated test account; live GitHub App Device Flow, Tailscale and Cloudflare
  validation.
- **Status honesty:** no live GitHub Device Flow, Git transport, Tailscale or
  Cloudflare validation has been performed. Browser WebView2 behaviour is
  unit-tested at the navigation/launch boundary, not exercised in a GUI here.

## Open decisions

- No remaining product decision blocks the local implementation. The live-provider
  and target-machine checks above require the pilot environment and credentials.
- Approve the native WebView2 helper window approach (vs external-browser compromise).
- Target OS matrix beyond Windows.

## Versioned registry recovery drill

Use a dedicated private GitHub repository for approved registry snapshots.
Review the export before committing it. It contains student and project data.
Keep full SQLite backups and broker credential recovery in their separate
protected backup locations.

1. Export the registry with poc registry-export and save it as registry.json.
2. Commit the reviewed file and push to the private recovery repository. Record
   the commit SHA and the snapshot date.
3. For a drill, retrieve registry.json from that SHA and run
   poc registry-import with --dry-run and --data-dir pointing to an empty drill directory.
4. Review the counts and errors. Import without --dry-run into the drill
   directory, run poc check there, and compare the restored records with the export.
5. Deploy the recovered registry after the operators review it. Restore the full
   local SQLite backup when recovery also requires activity, requirements,
   checks, or the event journal.

The local versioned drill used a bare Git remote and restored all four
students, five projects, five repositories and two milestones with SQLite
integrity ok. A drill against the pilot's private GitHub recovery repository
is still needed.
