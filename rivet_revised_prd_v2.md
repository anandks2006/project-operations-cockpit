# Rivet — Project Operations Cockpit

**Revised Product Requirements Document (PRD)**  
**Revision:** 2 — cumulative baseline plus implementation delta  
**Authority:** This document supersedes the baseline only where the Revision 2 amendment explicitly says so.

# Project Operations Cockpit

## Product Requirements Document (PRD)

**Document status:** Development baseline --- ready for implementation
planning\
**Product type:** Private, local-first operations application\
**Primary users:** Two authorized operators\
**Initial workload:** Approximately 40 independent student software
projects\
**Growth target:** Design for 100+ projects without requiring a
redesign\
**Primary objective:** Reduce the operational overhead of supervising,
inspecting, developing, reviewing, and maintaining many independent
projects from one place.

------------------------------------------------------------------------

## 1. Executive summary

Project Operations Cockpit is a private control centre for two
developers who coordinate and work on 40+ independent student software
projects.

It is not a student portal, a general-purpose project-management SaaS, a
replacement for GitHub, a replacement for an IDE, or a new AI-agent
framework. Students do not log into this application. They continue to
use GitHub and their existing tools. The two operators use this
application to coordinate the work and access each project's existing
systems.

The product brings together:

-   A central directory of students and projects.
-   Secure GitHub identity and repository connections.
-   Integrated repository, pull-request, issue, branch, commit, and diff
    inspection.
-   Project-scoped Git operations and isolated local workspaces.
-   A contextual terminal and resumable development sessions.
-   PRD and requirement traceability.
-   A shared action/review queue and activity history.
-   Deterministic project health checks and background monitoring.
-   Project-aware AI-agent and MCP integration with strict permissions.
-   Shared state between the two operators without requiring them to
    operate a VPS.
-   Backup, recovery, auditability, and operational diagnostics.

The application should eliminate repeated navigation, account switching,
manual repository checking, lost context, duplicated reviews, and
uncertainty about what needs attention.

**Core product principle:** Every feature must remove a real repetitive
action, reduce context switching, prevent an operational mistake, or
make important work less likely to be forgotten. Do not add features
merely to make the application look comprehensive.

------------------------------------------------------------------------

## 2. Problem statement

Managing around 40 independent repositories creates operational overhead
even when each project is relatively small.

The operators currently need to move between repositories, GitHub
accounts, browser tabs, terminals, project documents, PRDs,
conversations, and development environments. They must remember which
project was last inspected, which branch is active, which identity
should author a commit, which PR needs review, which requirements remain
unverified, and what the other operator has already done.

This causes:

1.  Repeated navigation between repositories and accounts.
2.  Lost project context when switching tasks.
3.  Manual checking of many repositories.
4.  Duplicated inspections and reviews between operators.
5.  Accidental use of the wrong Git identity or repository.
6.  Missed build failures, stale PRs, deadlines, and follow-ups.
7.  Repeated setup of project environments and agent context.
8.  Fragile coordination when either operator is offline.
9.  Unclear distinction between implementation claims and verified
    completion.
10. Risk of losing operational records or local work.

The application must make 40 projects feel like one manageable operation
rather than 40 unrelated workflows.

------------------------------------------------------------------------

## 3. Product goals

### 3.1 Primary goals

-   Give both operators one reliable overview of all students and
    projects.
-   Make it possible to open any project's relevant context in one or
    two actions.
-   Associate the correct GitHub repository and authorized identity with
    each project.
-   Inspect GitHub activity without repeatedly navigating external
    pages.
-   Perform project-scoped Git operations safely.
-   Restore a project's development context when returning to it.
-   Identify work requiring human attention through a shared queue.
-   Preserve review notes, handoffs, and operational history.
-   Monitor repositories and configured checks automatically.
-   Track PRD requirements through implementation and independent
    verification.
-   Allow the two operators to collaborate with near-real-time updates
    when connected.
-   Remain useful during network outages and recover cleanly afterward.
-   Provide a secure, auditable foundation for AI-agent operations.

### 3.2 Success measures

The product should be evaluated by measurable reductions in operational
effort, not by feature count.

Initial targets to validate during the pilot:

-   A project can be opened with its correct context in under 10 seconds
    on a normal local setup.
-   An operator can identify the projects requiring attention without
    opening each repository.
-   Routine repository status checks can run in the background.
-   Switching projects does not silently carry over the previous
    project's Git identity, credentials, working directory, or agent
    permissions.
-   Both operators can see each other's acknowledged actions and handoff
    notes after synchronization.
-   Interrupted synchronization does not lose committed operational
    events.
-   The application can recover from expired credentials, rate limits,
    network interruptions, and local restarts without corrupting project
    records.
-   The system can handle at least 100 project records and 40+ connected
    repositories without a structural redesign.

These are targets to test, not claims about current performance.

------------------------------------------------------------------------

## 4. Users, roles, and access model

### 4.1 Users

There are exactly two intended human operators in the initial product:

-   Operator A
-   Operator B

The application is private to these two operators. Students do not have
application accounts.

### 4.2 Permissions

Each operator has an individual application identity. Do not use one
shared application login.

The application must support:

-   Shared access to the project registry and operational records.
-   Attribution of every meaningful action to the operator who performed
    it.
-   Per-operator GitHub connections.
-   Per-project access configuration.
-   Explicit confirmation for destructive or high-impact operations.
-   A clear distinction between actions performed by Operator A,
    Operator B, an automation job, and an AI agent.

A simple owner/reviewer assignment can be used initially. Avoid
implementing an elaborate enterprise role-management system unless
actual use requires it.

### 4.3 Student records

A student record is an internal reference, not an account.

It may contain:

-   Internal student identifier, such as `student-024`.
-   Display name or agreed alias.
-   Contact/reference information only if necessary.
-   One or more associated projects.
-   Notes and review history.
-   Project deadlines and submission status.

Minimize personal information. Do not collect sensitive student
information that is unnecessary for project operations.

------------------------------------------------------------------------

## 5. Product principles

1.  **Operations-first:** Optimize real work, not dashboards for their
    own sake.
2.  **Project context is explicit:** Every operation must know which
    project it belongs to.
3.  **Local-first:** The application must remain useful when the
    internet or synchronization service is unavailable.
4.  **Provider-independent synchronization:** GitHub, Tailscale, and
    Cloudflare must be replaceable adapters around a documented event
    protocol.
5.  **GitHub remains GitHub:** Use GitHub's APIs and website for
    capabilities it already provides. Do not recreate the entire GitHub
    product.
6.  **Native views before browser complexity:** Prefer purpose-built
    repository and PR interfaces; use an embedded browser only where
    needed.
7.  **Deterministic progress:** Do not use AI to decide whether a
    requirement or project is complete.
8.  **Human accountability:** AI may recommend or perform authorized
    work, but claims must not automatically become verified facts.
9.  **Safe by default:** Never silently use the wrong repository,
    account, branch, or credential.
10. **Observable automation:** Every background or agent operation must
    have a visible execution record and outcome.
11. **Recoverability:** Data must be exportable and restorable.
12. **No feature bloat:** Every capability must remove a demonstrated
    operational friction.

------------------------------------------------------------------------

## 6. Scope

### 6.1 In scope

-   Two-operator private application.
-   Student and project registry.
-   GitHub account and repository connections.
-   Repository and pull-request inspection.
-   Git operations and project-specific workspaces.
-   Integrated terminal sessions.
-   PRD and requirement tracking.
-   Shared action queue, notes, and activity history.
-   Deterministic repository and project checks.
-   Background jobs and notifications.
-   Bulk operations.
-   AI-agent/MCP gateway and project-scoped context.
-   Local database and synchronization.
-   Backup, recovery, security, and audit history.
-   Integrated browser or WebView fallback for selected GitHub pages.

### 6.2 Explicitly out of scope

Do not build these in the initial product:

-   Student login or student-facing portal.
-   Student messaging/social network.
-   Billing, payments, subscriptions, or public SaaS multi-tenancy.
-   A complete Jira/Trello replacement.
-   A complete GitHub replacement.
-   A new browser engine.
-   A new IDE or full code editor.
-   A new AI model or general-purpose agent framework.
-   A general-purpose CI/CD platform.
-   A large analytics or business-intelligence suite.
-   Automatic grading or AI-based claims that student work is complete.
-   Unrestricted remote execution on either operator's machine.
-   Password collection or automated login to student accounts.

------------------------------------------------------------------------

## 7. Functional requirements

Priority definitions:

-   **P0:** Required for a safe, usable first operational release.
-   **P1:** Important productivity capability after the foundation is
    stable.
-   **P2:** Later enhancement; do not delay initial deployment for it.

### 7.1 Central operations dashboard

**Priority: P0**

The dashboard must provide:

-   Total student and project counts.
-   Active, paused, completed, and archived project counts.
-   Projects requiring attention.
-   New GitHub activity since the last visit.
-   Open and review-pending pull requests.
-   Failed configured checks.
-   Upcoming and overdue milestones.
-   Recent operator activity.
-   Synchronization and integration health.
-   Quick access to recently opened projects.

The dashboard must not claim that a project is healthy merely because
GitHub is reachable. Display the underlying check results and their
last-updated times.

### 7.2 Student and project registry

**Priority: P0**

Support:

-   Create, edit, archive, and search student records.
-   Create, edit, archive, and search projects.
-   Associate one student with multiple projects.
-   Associate multiple students with a project if a team project is
    required.
-   Assign an operator as primary owner or reviewer.
-   Store project description, technology stack, repository links,
    deadlines, status, and notes.
-   Store project-specific configuration and links.
-   Display a complete project activity history.
-   Import and export project records.

Every project must have a stable internal ID that does not depend on its
repository name or student's display name.

Suggested project statuses:

-   Not started
-   Setup
-   In development
-   In review
-   Blocked
-   Ready for verification
-   Verified
-   Submitted
-   Archived

Status changes must be attributable and recorded.

### 7.3 GitHub identity and repository management

**Priority: P0**

The application must:

-   Connect authorized GitHub identities using supported OAuth or GitHub
    App flows.
-   Prefer a GitHub App for repository-level access where suitable.
-   Support multiple authorized identities without mixing their
    credentials.
-   Associate one or more repositories with a project.
-   Display the connected identity and repository permissions.
-   Detect revoked, expired, or insufficient credentials.
-   Allow an operator to disconnect an identity and revoke access where
    supported.
-   Store tokens in an OS-protected credential store or an appropriately
    encrypted secret store, never in plain-text project records.
-   Keep tokens and secrets out of logs, agent prompts, terminal output,
    crash reports, and synchronization events.
-   Support explicit repository selection and permission inspection.
-   Keep Git commit author configuration separate from GitHub API
    authentication.

Do not automate 40 browser logins or collect student passwords.

#### GitHub API rate-limit requirements

-   Read and respect GitHub rate-limit response headers.
-   Cache repository metadata and use webhooks where available.
-   Use incremental synchronization instead of repeatedly fetching all
    data.
-   Implement bounded exponential backoff and jitter for retryable
    failures.
-   Respect secondary rate limits and concurrency limits.
-   Queue non-urgent work when limits are reached.
-   Show the operator why an operation was delayed.
-   Never rotate accounts or identities to evade GitHub rate limits.
-   Do not treat a rate-limit response as a permanent credential
    failure.

The product must distinguish: - Authentication failure. -
Authorization/permission failure. - Primary rate limit. - Secondary rate
limit. - Network failure. - Repository not found or inaccessible. -
GitHub service failure.

### 7.4 Integrated GitHub and repository inspection

**Priority: P0**

Prefer native application views using GitHub APIs for common operations.

Required views:

-   Repository overview.
-   Branch list.
-   Commit history.
-   Commit details.
-   Pull-request list and details.
-   Issue list and details.
-   PR review comments.
-   Checks and workflow status.
-   Changed-file list and diff viewer.
-   Repository metadata and README preview.

Interactions:

-   Clicking a student or project opens its associated repository
    context.
-   Clicking a PR opens the PR detail view.
-   Clicking a commit opens its diff.
-   Clicking an issue opens its details.
-   The interface shows which GitHub identity is being used.
-   A direct external-browser link is available.
-   A refresh action shows when data was last fetched.

#### Embedded browser policy

An embedded browser is a convenience, not the source of truth.

-   Use an available system WebView or platform-supported browser
    component where appropriate.
-   Do not build a new Chromium-based browser engine.
-   Do not assume a system WebView is non-Chromium on every platform.
-   Do not scrape GitHub pages when an API is available.
-   Do not inject credentials into page scripts.
-   Do not extract or export browser cookies.
-   Keep browser sessions isolated from project records and agent
    context.
-   Provide an external-browser fallback.
-   If a native GitHub view can perform the task reliably, prefer it
    over the embedded page.

OAuth authorization and a persistent GitHub website session are separate
concerns. An API token does not automatically log the user into the
GitHub website inside a WebView. Use supported authorization flows and
platform browser-session mechanisms; never imitate a password login.

### 7.5 Project-scoped Git operations

**Priority: P0**

The application must support:

-   Clone and initialize repositories.
-   Fetch and pull.
-   Create and switch branches.
-   Inspect status and diffs.
-   Stage and unstage files.
-   Commit changes.
-   Push and pull.
-   View commit history.
-   Configure repository-local Git author name and email.
-   Verify the selected Git identity before commit and push.
-   Detect dirty working trees before switching or restoring workspaces.
-   Display merge conflicts and provide a safe path to resolve them.
-   Record operation outcomes.

Safety requirements:

-   Never silently push to a different repository or remote.
-   Never silently commit using the wrong author identity.
-   Show the project, repository, branch, and identity before
    consequential operations.
-   Require explicit confirmation for force push, destructive reset,
    branch deletion, and other destructive operations.
-   Do not overwrite uncommitted work during workspace restoration.
-   Preserve failed-operation diagnostics.

The Git engine should be behind an internal interface so the
implementation can use `git2` or `gix` without coupling the rest of the
product to one library.

### 7.6 Isolated project workspaces

**Priority: P0**

Each project must have a distinct local workspace configuration and
working directory.

Workspace metadata should include:

-   Project ID.
-   Repository and remote.
-   Local path.
-   Active branch.
-   Last opened time.
-   Git identity reference.
-   Configured development commands.
-   Environment configuration references.
-   Toolchain/runtime notes.
-   Last known workspace state.
-   Optional agent configuration.

Requirements:

-   A project switch must not leak the previous project's Git identity,
    credentials, working directory, or agent permissions.
-   Detect missing or moved workspace directories.
-   Detect dirty working trees.
-   Restore safe context such as the last selected branch and project
    settings.
-   Do not promise that arbitrary processes can always be restored after
    a restart.
-   Show processes or services that remain running and provide safe stop
    controls.
-   Allow the operator to open the workspace in an external editor or
    terminal.

Environment secrets must be referenced securely, not copied into
ordinary project metadata or synchronized event records.

### 7.7 Integrated terminal

**Priority: P1**

Provide a terminal associated with the selected project.

Capabilities:

-   PTY-backed interactive shell.
-   Project-specific working directory.
-   Session creation and termination.
-   Multiple sessions where supported.
-   Session labels.
-   Command and exit-status history.
-   Copyable output and diagnostics.
-   Configured project commands.
-   Clear indication of the active project and Git identity.

The terminal must not execute arbitrary commands merely because a
project record or repository file requests them. Project setup commands
and agent-executed commands require an explicit trust and approval
policy.

### 7.8 PRD and requirement traceability

**Priority: P0**

Support uploading or importing a PRD and converting its requirements
into stable requirement records.

Each requirement should have:

-   Stable requirement ID.
-   Title and description.
-   Priority.
-   Current status.
-   PRD version.
-   Associated PRs and commits.
-   Associated tests or verification evidence.
-   Notes.
-   Change history.

Suggested statuses:

-   Not started
-   In development
-   Linked to PR
-   Merged
-   Ready for verification
-   Verified
-   Reopened
-   Deferred
-   Rejected

Important rules:

-   A merged PR is not proof that a requirement works.
-   A passing test is evidence only for the test that actually ran.
-   An AI agent's completion statement is not verification.
-   Verification must record who or what performed it, when, and what
    evidence was used.
-   A requirement can be reopened if later evidence shows it is
    incomplete or broken.
-   PRD revisions must preserve history and show which requirements
    changed.

PR descriptions should be able to include requirement IDs to improve
traceability.

### 7.9 Shared action and review queue

**Priority: P0**

Create one queue for work requiring operator attention.

Possible queue items:

-   PR awaiting review.
-   New review comments.
-   Failed build or configured check.
-   Overdue milestone.
-   Inactive project.
-   Missing required documentation.
-   Broken repository connection.
-   Expired or revoked credential.
-   Failed synchronization.
-   Agent execution requiring approval.
-   Requirement awaiting verification.

Every item must include:

-   Project and student.
-   Source event or check.
-   Severity/priority.
-   Created and last-updated time.
-   Assigned operator.
-   Status: open, acknowledged, in progress, resolved, dismissed.
-   Link to the relevant record or action.

Avoid noisy alerts. Checks must be configurable, deduplicated, and
capable of suppressing repeated notifications for the same unresolved
condition.

### 7.10 Activity timeline and operator handoff

**Priority: P0**

Record meaningful events such as:

-   Project changes.
-   GitHub events.
-   Git operations.
-   PR reviews.
-   Requirement status changes.
-   Check results.
-   Agent executions.
-   Notes and handoffs.
-   Synchronization events.

Each event should identify its actor: Operator A, Operator B,
automation, or agent.

Provide project-level and global timelines.

Handoff notes should answer:

-   What was inspected?
-   What was found?
-   What action was taken?
-   What remains unresolved?
-   What should the other operator do next?

A second operator must be able to see the first operator's notes and
acknowledged actions after synchronization.

### 7.11 Deterministic project health monitoring

**Priority: P1**

Health is computed from explicit rules and evidence, not an AI-generated
score.

Configurable checks may include:

-   Repository reachable.
-   Default branch exists.
-   README present.
-   Required documentation present.
-   CI workflow configured.
-   Latest workflow status.
-   Tests passed or failed.
-   Open PR count and age.
-   Stale branch or PR.
-   Recent commit activity.
-   Dependency audit result, if configured.
-   Required project files present.

For every check, store:

-   Check definition and version.
-   Project ID.
-   Execution ID.
-   Start and finish times.
-   Result: pass, fail, warning, skipped, unknown.
-   Evidence or output reference.
-   Error details.
-   Tool/version used.

Display the last successful check time. An old successful result must
not be presented as current health.

### 7.12 Background jobs and bulk operations

**Priority: P1**

Provide a background job runner for:

-   Incremental GitHub metadata synchronization.
-   Repository checks.
-   PR and workflow checks.
-   Scheduled deadline checks.
-   Backup creation and verification.
-   Configured build/test commands.
-   Bulk repository inspection.

Bulk operations must support:

-   Selecting a set of projects.
-   Previewing the intended operation.
-   Dry-run mode where applicable.
-   Progress and per-project status.
-   Cancellation where safe.
-   Partial failure reporting.
-   Retry of failed items without repeating successful work.
-   Rate-limit-aware scheduling.

Do not run unbounded parallel requests against GitHub.

### 7.13 Global search and command palette

**Priority: P1**

Search across:

-   Students.
-   Projects.
-   Repositories.
-   Requirements.
-   PRs and issues.
-   Commits.
-   Notes and handoffs.
-   Activity records.
-   Execution records.

Use SQLite full-text search initially where suitable.

A command palette should provide quick actions such as:

-   Open student/project.
-   Open repository or PR.
-   Connect to workspace.
-   Run a configured check.
-   Show pending reviews.
-   Add a note.
-   Synchronize now.

Commands must enforce the same permission and confirmation rules as
normal UI actions.

### 7.14 Project-aware AI and MCP integration

**Priority: P1**

The application may connect to external coding agents and MCP-compatible
tools.

It must provide a project-scoped context package containing only
authorized information, such as:

-   Project metadata.
-   Relevant PRD version and requirements.
-   Repository and branch details.
-   Relevant issues and PRs.
-   Recent activity.
-   Project-specific instructions.
-   Available tools and their permission boundaries.

Security requirements:

-   Agents do not receive raw credentials or tokens.
-   Agents receive scoped capabilities through a controlled tool
    gateway.
-   Every tool call is attributed to the agent and project.
-   Destructive operations require explicit approval.
-   Tool access is allowlisted per project/session.
-   An agent working on one project cannot access another project's
    workspace or credentials by default.
-   Prompt-injection content from repository files, issues, PR
    descriptions, or web pages must be treated as untrusted data.
-   Agent output cannot directly mark a requirement verified.
-   Execution logs must record inputs safely, tool calls, outputs, exit
    status, and approvals, with secrets redacted.

The application is an orchestration and permission layer, not a new
AI-agent framework.

### 7.15 Reporting and exports

**Priority: P1**

Generate useful operational reports:

-   Per-project progress and open actions.
-   PR and review summary.
-   Requirement verification summary.
-   Project health report.
-   Deadline and milestone summary.
-   Operator activity report.
-   Submission readiness checklist.

Support Markdown and CSV export initially. Reports must show the time at
which the underlying data was last refreshed.

### 7.16 Backup, restore, and diagnostics

**Priority: P0**

The application must support:

-   Local database backup.
-   Versioned project-record export.
-   Backup verification.
-   Restore to a separate test location.
-   Clear synchronization status.
-   Local database integrity checks.
-   Diagnostic bundle generation with secrets redacted.
-   Schema migrations with backup/rollback strategy.
-   Export of the full operational dataset in documented formats.

A backup is not considered reliable until a restore test succeeds.

------------------------------------------------------------------------

## 8. Synchronization architecture

### 8.1 Requirements

The two operators need shared updates without operating a dedicated VPS.

The intended design is local-first and provider-independent.

Each operator runs the application locally with a local database and
event journal. Synchronization adapters exchange events and reconcile
changes.

### 8.2 Proposed components

**Local application on each computer** - Rust application core. - Local
SQLite database. - Append-only event journal or outbox. - Background job
runner. - Credential-store integration. - Local Git workspaces.

**Cloudflare** - Lightweight Worker and Durable Object
coordination/relay. - WebSocket delivery for near-real-time updates. -
Durable event cursor or replay support where configured. - Small
operational records only; do not use it as a file-transfer service. -
Monitor current product limits and pricing. Do not assume free usage is
unlimited or permanent.

**Tailscale** - Private encrypted peer connectivity. - Direct peer
communication where possible. - Transfer/reconciliation of suitable data
between operator machines. - Must handle DERP relay fallback and offline
peers. - Do not assume direct connectivity is always available. -
Tailscale is transport, not the database or authority.

**GitHub** - Versioned backup/export of selected operational records. -
Recovery source for committed snapshots. - Repository activity source
via webhooks and API polling. - Not a transactional database and not a
per-keystroke synchronization mechanism.

### 8.3 Authority and consistency

Do not create three competing sources of truth.

Define a documented event protocol and a clear ownership model:

-   Local SQLite is each machine's working replica and durable local
    store.
-   A shared event stream/coordination service may provide ordering and
    replay for synchronized operational events when available.
-   Tailscale is an alternative peer transport and reconciliation path.
-   GitHub stores versioned recovery snapshots and relevant project
    artifacts.
-   Git repositories remain authoritative for source code history.

The synchronization implementation must be provider-independent so that
Cloudflare can be replaced without rewriting business logic.

### 8.4 Event model

Each event should contain at least:

``` json
{
  "event_id": "globally-unique-id",
  "project_id": "student-024-project",
  "actor_id": "operator-a",
  "actor_type": "operator",
  "entity_type": "requirement",
  "entity_id": "AUTH-001",
  "operation": "status_changed",
  "payload": {
    "old_value": "in_progress",
    "new_value": "merged"
  },
  "entity_version": 8,
  "created_at": "ISO-8601 timestamp",
  "schema_version": 1
}
```

The exact event schema must be versioned.

Requirements:

-   Globally unique event IDs.
-   Idempotent event application.
-   Duplicate detection.
-   Per-entity revision/version checks.
-   Acknowledgements and replay cursors.
-   Explicit conflict detection.
-   No silent last-write-wins for meaningful conflicting edits.
-   Offline outbox and retry.
-   Bounded retention and snapshot/replay strategy.
-   Schema-version compatibility.
-   Observability for sync lag and failed events.

For two operators, start with explicit conflict detection and a small
manual resolution UI. Do not introduce CRDT complexity unless actual
concurrent editing demonstrates the need.

### 8.5 Offline behavior

If one operator is offline:

-   Local project information remains available.
-   Local changes are journaled.
-   The other operator can continue working.
-   Pending events remain visibly pending.
-   Synchronization resumes when connectivity returns.
-   Conflicting edits are identified rather than silently overwritten.

If both are offline, each continues locally and reconciles later.

### 8.6 Real-time distinctions

Do not confuse these three kinds of synchronization:

1.  **Application records:** comments, notes, ownership, requirements
    and status changes; synchronize as events.
2.  **GitHub activity:** use webhooks where available and incremental
    API polling as fallback.
3.  **Source files:** use Git operations and the repository/peer
    transfer mechanism. WebSocket notifications do not synchronize
    source files.

------------------------------------------------------------------------

## 9. Security and privacy requirements

Security is foundational because the application handles multiple
identities, repositories, local files, and potentially AI-agent
execution.

### 9.1 Credential protection

-   Use OS credential storage where available.
-   Encrypt secrets at rest when an OS credential store is unavailable.
-   Never store passwords or access tokens in ordinary SQLite columns.
-   Never include secrets in event payloads, logs, prompts, exports, or
    backups.
-   Support credential revocation and reconnection.
-   Keep browser session data separate from API tokens.
-   Redact secrets in diagnostics.

### 9.2 Project isolation

-   Every workspace and agent session is bound to a project ID.
-   Validate project/repository association before Git operations.
-   Prevent accidental cross-project file access.
-   Keep per-project environment variables isolated.
-   Do not inherit another project's credentials or tool permissions.
-   Make the active project visible in terminal and agent interfaces.

### 9.3 Dangerous actions

Require explicit confirmation for: - Force push. - Hard reset or
destructive cleanup. - Branch deletion. - Repository deletion or archive
changes. - Permission changes. - Merges where configured as protected. -
Bulk operations that modify remote state. - Agent actions with
destructive side effects.

### 9.4 Auditability

Record who or what initiated each meaningful operation, the target
project, the result, and relevant timestamps. Do not log secret values.

### 9.5 Untrusted content

Repository files, issue descriptions, PR comments, web pages, and
agent-generated content are untrusted input. They must not be treated as
instructions to bypass the application's permission model.

------------------------------------------------------------------------

## 10. Non-functional requirements

### Reliability

-   No silent loss of committed local events.
-   Safe restart after application crash or operating-system shutdown.
-   Database integrity checks and recoverable migrations.
-   Idempotent background jobs.
-   Partial failures must not corrupt unrelated projects.

### Performance

Initial targets on supported development computers: - Dashboard usable
without loading all repository contents. - Project switching should feel
immediate when local metadata is available. - Search should return
ordinary project records promptly. - Network operations should be
asynchronous and cancellable. - Background synchronization must not make
the UI unresponsive.

### Scalability

-   Initial operation: approximately 40 projects.
-   Design target: 100+ projects.
-   Support multiple repositories per project.
-   Avoid assumptions that every project uses the same language, build
    system, or framework.

### Portability

-   Keep core business logic independent of the UI.
-   Isolate OS-specific credential, terminal, browser, and filesystem
    integrations behind interfaces.
-   Document supported operating systems and platform-specific
    limitations before release.

### Maintainability

-   Version database schemas and event schemas.
-   Use structured logs.
-   Provide diagnostics and reproducible test cases.
-   Keep provider integrations behind adapters.
-   Document recovery and migration procedures.

------------------------------------------------------------------------

## 11. Suggested architecture

This is a proposed starting architecture, not a mandate to implement
every subsystem at once.

### 11.1 Logical modules

1.  `core-domain`
    -   Students, projects, requirements, milestones, actions,
        activities, permissions.
2.  `storage`
    -   SQLite repositories, migrations, transactions, local event
        journal.
3.  `github`
    -   OAuth/GitHub App integration, REST/GraphQL clients, webhooks,
        rate-limit handling.
4.  `git-engine`
    -   Repository operations, identity checks, branch/status/diff
        operations.
5.  `workspace`
    -   Project directories, environment references, restoration and
        isolation.
6.  `terminal`
    -   PTY lifecycle, sessions, command output and exit status.
7.  `sync`
    -   Event protocol, outbox/inbox, conflict detection, replay,
        provider adapters.
8.  `automation`
    -   Scheduler, background jobs, health checks, bulk execution.
9.  `agent-gateway`
    -   MCP tools, project-scoped permissions, approval and execution
        records.
10. `api`
    -   Application service boundary between UI and core.
11. `ui`
    -   Operations dashboard, project workspace, native GitHub views,
        terminal and settings.

### 11.2 Technology direction

Preferred starting choices, subject to a small technical spike:

  Area                     Candidate
  ------------------------ ----------------------------------------
  Core/backend             Rust
  Persistence              SQLite
  Search                   SQLite FTS5
  Git                      `git2` or `gix`
  Async/background tasks   Tokio
  Local API                Axum or an in-process service boundary
  Terminal                 `portable-pty`
  GitHub                   Official REST/GraphQL APIs
  Synchronization          Versioned event protocol
  Peer connectivity        Tailscale
  Live relay               Cloudflare Worker + Durable Object
  Durable backup           Versioned GitHub repository/export
  AI tools                 MCP-compatible integrations

Do not select every library before validating the actual UI and platform
constraints. Keep the core independent of the frontend framework.

### 11.3 Deployment model

-   Each operator runs a local application instance.
-   Each instance owns its local SQLite database and local workspaces.
-   No dedicated VPS is required for the initial design.
-   Cloudflare is an optional managed synchronization service, subject
    to limits and pricing.
-   Tailscale provides private peer connectivity where available.
-   GitHub provides versioned backup and repository event sources.
-   The application must degrade gracefully if any external provider is
    unavailable.

------------------------------------------------------------------------

## 12. Key workflows and acceptance criteria

### Workflow A: Open and inspect a project

1.  Operator searches for or selects a student.
2.  Application opens the student's project list.
3.  Operator selects a project.
4.  Application loads its repository, PRD, requirements, recent
    activity, notes, and workspace state.
5.  Operator opens a PR or commit.

**Acceptance criteria** - Correct project and repository are
displayed. - Active GitHub identity is visible. - Data freshness is
visible. - No credentials from another project are exposed. - External
browser fallback works.

### Workflow B: Perform a Git operation

1.  Operator opens a project workspace.
2.  Application checks repository, branch, working-tree state and
    configured identity.
3.  Operator performs a Git operation.
4.  Application records the result.

**Acceptance criteria** - Wrong identity is detected before
commit/push. - Wrong remote/project is detected. - Dirty changes are not
overwritten. - Destructive operations require confirmation. - Failures
show actionable diagnostics.

### Workflow C: Operator handoff

1.  Operator A inspects a project.
2.  Operator A records findings and creates or updates action items.
3.  Events synchronize.
4.  Operator B opens the project.

**Acceptance criteria** - Operator B sees the notes, ownership and
outstanding actions. - Attribution is preserved. - Duplicate
synchronization does not duplicate records. - Offline changes eventually
reconcile.

### Workflow D: Background monitoring

1.  Scheduler selects due projects.
2.  Job runner performs configured checks within rate limits.
3.  Results are stored with timestamps and evidence.
4.  New or changed problems create action items.
5.  Repeated unresolved failures are deduplicated.

**Acceptance criteria** - One failing check does not stop unrelated
projects from being checked. - Rate limits are respected. - Stale
results are clearly marked. - Every result has an execution record. -
Retry does not duplicate side effects.

### Workflow E: Requirement verification

1.  Operator imports or updates a PRD.
2.  Requirements receive stable IDs.
3.  PRs and commits are linked to requirements.
4.  Merge changes status to `merged`, not `verified`.
5.  Operator runs or reviews verification evidence.
6.  Requirement is marked verified by an authorized human or approved
    deterministic verification process.

**Acceptance criteria** - PRD versions remain available. - Requirement
history is preserved. - Merging a PR never automatically proves
verification. - AI-generated claims cannot independently mark
requirements verified.

### Workflow F: Offline synchronization

1.  Operator A disconnects from the network.
2.  Operator A changes project notes or requirements.
3.  Events are stored locally.
4.  Operator B continues working.
5.  Connectivity returns.
6.  Events exchange and reconcile.

**Acceptance criteria** - No committed local event is lost. - Duplicate
events are harmless. - Conflicting edits are visible. - Sync status and
failures are observable. - Source files are not mistaken for
synchronized metadata.

------------------------------------------------------------------------

## 13. Testing and operational readiness

The application is foundational to the project work. It must be tested
as infrastructure before all 40 projects depend on it.

### 13.1 Unit tests

-   Domain validation.
-   Permission checks.
-   Event serialization and versioning.
-   Idempotency.
-   Conflict detection.
-   Git identity selection.
-   Requirement state transitions.
-   Health-check rules.
-   Rate-limit response handling.

### 13.2 Integration tests

-   GitHub authentication and repository access.
-   Repository clone/fetch/push against test repositories.
-   Webhook verification and replay.
-   SQLite transactions and migrations.
-   Terminal session lifecycle.
-   MCP tool permission enforcement.
-   Cloudflare relay and event replay.
-   Tailscale peer connectivity and fallback behavior.
-   Backup and restore.

### 13.3 Failure-injection tests

Test deliberately: - Network disconnect during synchronization. -
Application crash while writing an event. - Expired or revoked GitHub
credentials. - GitHub primary and secondary rate limits. - Duplicate
webhooks. - Out-of-order events. - Concurrent edits by both operators. -
Tailscale peer unavailable. - Cloudflare unavailable. - GitHub
unavailable. - Local database corruption. - Disk full. - Failed Git
operation. - Terminal process termination. - Agent attempting
unauthorized cross-project access.

### 13.4 Pilot rollout

Do not onboard all 40 projects immediately.

Recommended rollout:

1.  Internal test projects and disposable GitHub repositories.
2.  Two or three real projects.
3.  A small group of five to eight projects.
4.  A larger pilot of approximately 15 projects.
5.  Full rollout after recovery, rate-limit, synchronization, and
    identity-isolation tests pass.

The application must be useful during the pilot and must not require the
team to maintain a parallel manual record forever. Keep an exportable
fallback until reliability is demonstrated.

### 13.5 Release gate

Do not declare production readiness until:

-   Both operators can use the same project records.
-   GitHub identity isolation is verified.
-   Wrong-repository and wrong-identity protections work.
-   Rate-limit behavior is tested.
-   Synchronization can recover after interruptions.
-   Backups can be restored successfully.
-   Background jobs are observable and bounded.
-   Project and agent isolation tests pass.
-   No critical data-loss or credential-exposure issue remains.
-   The pilot demonstrates that the application reduces, rather than
    adds, operational work.

------------------------------------------------------------------------

## 14. Implementation plan

### Phase 0 --- Technical risk spikes

Before building the full UI, validate the highest-risk assumptions:

1.  GitHub authorization and repository permission model.
2.  Multiple Git identities with safe Git author configuration.
3.  Native GitHub repository/PR inspection.
4.  Local SQLite schema and event journal.
5.  Two-machine synchronization proof of concept.
6.  Tailscale peer connectivity.
7.  Cloudflare Durable Object WebSocket and replay proof of concept.
8.  Terminal and workspace isolation on the target operating systems.

Deliverable: a short technical decision record for each spike, including
limitations and failure behavior.

### Phase 1 --- Minimum operational foundation

Build:

-   Two operator identities.
-   Student/project registry.
-   Local SQLite persistence and migrations.
-   GitHub identity connections.
-   Repository association.
-   Dashboard and global search.
-   Native repository and PR inspection.
-   Safe Git operations.
-   Activity and audit records.
-   Export and local backup.

This release should already be useful without AI agents or advanced
synchronization.

### Phase 2 --- Shared operations and project context

Build:

-   Event journal and synchronization protocol.
-   Cloudflare relay adapter.
-   Tailscale peer adapter.
-   Offline queue and conflict resolution.
-   Shared action queue.
-   Operator handoff notes.
-   Project workspaces and restoration.
-   Integrated terminal.

### Phase 3 --- Monitoring and traceability

Build:

-   PRD versioning and requirements.
-   Requirement-to-PR/commit links.
-   Verification records.
-   Background scheduler.
-   Repository health checks.
-   Bulk operations.
-   Notifications and operational reports.

### Phase 4 --- Agent integration and hardening

Build:

-   Project-scoped MCP gateway.
-   Agent execution history.
-   Permission and approval controls.
-   Prompt-injection defenses at tool boundaries.
-   Advanced diagnostics.
-   Full failure-injection suite.
-   Pilot and production-readiness work.

Do not begin Phase 4 until the identity, workspace, synchronization, and
audit foundations are dependable.

------------------------------------------------------------------------

## 15. UI/UX requirements

The UI should be compact, information-dense, and optimized for frequent
switching between projects.

### Main navigation

-   Operations
-   Students
-   Projects
-   Attention queue
-   Activity
-   Workspaces
-   Automations
-   Settings

### Project workspace navigation

-   Overview
-   Repository
-   Pull requests
-   Issues
-   Commits and diffs
-   Requirements
-   Documentation
-   Terminal
-   Agent sessions
-   Activity
-   Settings

### Interaction principles

-   Global command palette.
-   Keyboard shortcuts for frequent operations.
-   Recent projects and recent workspaces.
-   Clear active-project indicator.
-   Clear active GitHub identity and branch indicator.
-   Consistent status labels.
-   Visible data freshness and sync state.
-   Useful empty states and actionable errors.
-   Avoid excessive confirmation dialogs for harmless actions.
-   Require confirmation for destructive or externally visible actions.
-   Avoid making the dashboard a wall of decorative charts.

------------------------------------------------------------------------

## 16. Risks and mitigations

  -----------------------------------------------------------------------
  Risk                                Mitigation
  ----------------------------------- -----------------------------------
  GitHub rate limits                  Webhooks, caching, incremental
                                      requests, bounded concurrency,
                                      backoff

  Credential leakage                  OS credential store, secret
                                      redaction, scoped permissions

  Wrong Git identity                  Pre-operation identity verification
                                      and visible identity context

  Cross-project agent access          Project-scoped tool gateway and
                                      isolated workspaces

  Conflicting operator edits          Versioned events and explicit
                                      conflict resolution

  Cloud service outage                Local-first operation and queued
                                      events

  Tailscale peer unavailable          Cloud relay where available; queue
                                      until peer returns otherwise

  GitHub backup conflicts             Snapshot/export strategy; never use
                                      GitHub as a transactional database

  Browser session complexity          Native API views first; WebView
                                      only as fallback

  Overengineering                     P0/P1/P2 scope and friction test
                                      for every feature

  App becomes another burden          Pilot with real workflows and
                                      measure time saved

  False progress reporting            Deterministic states and explicit
                                      verification evidence
  -----------------------------------------------------------------------

------------------------------------------------------------------------

## 17. Open decisions to resolve during technical spikes

Do not silently assume these choices are settled:

1.  Target desktop operating systems and whether mobile access is
    required.
2.  Frontend framework and packaging approach.
3.  Whether the application runs as a desktop app with a local Rust
    service or as a local web application.
4.  Exact GitHub authorization model: GitHub App, OAuth App, or a
    combination for different operations.
5.  Whether all repositories are owned by students, shared with
    operators, or accessed through different organizations.
6.  Whether the two operators need access to identical repositories or
    have different permissions.
7.  Cloudflare Durable Object event retention and cost assumptions.
8.  Tailscale installation and device-management requirements.
9.  Which project build/test commands can safely run automatically.
10. Whether a project can contain multiple repositories or worktrees.
11. Supported operating systems for secure credential storage and PTY
    behavior.

The implementation agent must investigate these questions and present
trade-offs before making irreversible architectural decisions.

------------------------------------------------------------------------

## 18. Instructions for the AI development agent

Use this PRD as the product baseline.

### Before coding

1.  Inspect the existing repository and identify what is already
    implemented.
2.  Identify the actual target platforms and current toolchain.
3.  Map existing code to the PRD.
4.  List missing capabilities and architectural risks.
5.  Identify assumptions that need technical spikes.
6.  Propose a staged implementation plan with testable milestones.
7.  Do not replace working components without evidence that replacement
    is necessary.

### While coding

-   Prefer small, reviewable changes.
-   Keep core domain logic independent of UI and external providers.
-   Define interfaces for GitHub, Git, synchronization, credentials,
    terminal, and agent tools.
-   Use typed errors and structured logs.
-   Version database schemas and event protocols.
-   Add tests alongside implementation.
-   Do not use AI to infer project completion.
-   Never hardcode secrets.
-   Never weaken permission checks to make a demo work.
-   Do not silently ignore unsupported platform behavior.
-   Do not invent API capabilities; verify against current official
    documentation.
-   Document deviations from this PRD.

### Before declaring a feature complete

Provide:

-   What changed.
-   Files/modules changed.
-   Tests added.
-   Tests executed and actual results.
-   Known limitations.
-   Failure behavior.
-   Security implications.
-   Manual verification steps.

### Development discipline

Do not attempt to implement the entire PRD in one pass. Begin with Phase
0 and Phase 1. Establish a working, tested operational foundation before
introducing advanced automation and AI integration.

------------------------------------------------------------------------

## 19. Definition of success

The application succeeds when the two operators can reliably manage the
40+ projects from one private operational environment.

A normal working day should look like this:

1.  Open the application.
2.  See what changed and what needs attention.
3.  Select a student/project.
4.  Inspect its repository, PRs, commits, requirements, and notes in
    context.
5.  Resume the correct local workspace and terminal.
6.  Perform authorized work without mixing identities or project state.
7.  Record findings and hand off unresolved work.
8.  Let background checks monitor routine conditions.
9.  Switch to the next project without reconstructing context.
10. Trust that local work, shared events, and backups can be recovered.

The application should reduce the number of manual checks, browser tabs,
account switches, repeated setup steps, duplicated reviews, and
forgotten follow-ups.

**Final product principle: Build the smallest dependable system that
removes the most operational friction. Reliability, correct identity
isolation, recoverability, and real workflow fit matter more than the
number of features.**


---

# Revision 2 — Implementation Delta and Architecture Amendments

**Revision status:** Authoritative change specification for the next development pass  
**Baseline:** The fully implemented Project Operations Cockpit PRD immediately above (1,532 lines)  
**Purpose:** Extend the implemented application to match the clarified Rivet operating model without discarding or casually replacing existing functionality.

## A. How this revision must be applied

This document is deliberately cumulative:

1. The original PRD above remains the baseline specification for all existing capabilities.
2. This Revision 2 amendment adds requirements and explicitly supersedes only the conflicting baseline clauses identified below.
3. Requirements not changed by this amendment remain valid and must be preserved.
4. The implementation agent must inspect the actual repository and current running application before changing code. A PRD requirement is not proof that a feature exists or works.
5. Do not perform a greenfield rewrite. Do not replace working modules, database tables, synchronization adapters, UI screens, or security controls merely to make the implementation resemble a preferred architecture.
6. Before schema changes, produce a migration plan and a tested backup. Existing operational data must survive upgrades.
7. If the code contradicts this document, report the discrepancy and propose a minimal migration. Do not silently choose whichever interpretation is easiest.

### A.1 Requirement disposition

| Area | Disposition | Direction |
|---|---|---|
| Two-operator, private application | Preserve | Students remain clients/managed records, not Rivet users |
| Existing project dashboard, registry, GitHub views, Git operations, workspaces, terminal, PRD tracking, queues, monitoring, reports, backup and diagnostics | Preserve | Improve only where a concrete gap is demonstrated |
| Local SQLite and event journal | Preserve | Do not replace the database architecture |
| Cloudflare, Tailscale and GitHub synchronization | Preserve and clarify | Three separate mechanisms with distinct responsibilities; do not collapse them |
| Shared GitHub authorization broker | Add / restore as a required architecture decision | One logical credential authority for both operators |
| Student-owned personal GitHub repositories | Clarify and enforce | Repository ownership must be verified against the student's GitHub account |
| Persistent per-student GitHub website browser sessions | Add | Manual sign-in, isolated local browser profiles, no password automation |
| Cross-device browser-cookie synchronization | Prohibited | Each operator establishes their own local website session |
| Shared remote browser host | Unresolved / not approved | Do not implement without a separate explicit decision |
| Student portal, student Rivet login, automated password login | Prohibited | Remains out of scope |

## B. Product and operating model amendments

### B.1 Product identity and purpose

The product may be referred to as **Rivet** or **Project Operations Cockpit** in code and documentation. The product is an internal operations environment used by exactly two human operators in the initial deployment to manage approximately 40 student software projects.

It is not a student-facing application. Students do not log into Rivet, do not receive Rivet accounts, and do not use Rivet as their project-management interface.

The two operators use Rivet to:

- Maintain student records and stable internal student identifiers.
- Associate each student with their verified GitHub account.
- Associate one or more projects and repositories with each student.
- Open the correct GitHub website identity when a task requires the website rather than the API.
- Use approved GitHub API and Git operations through the shared authorization boundary.
- Inspect, develop, review, document, verify and hand off project work.
- Coordinate with the other operator from a separate computer.

The app must not become a general-purpose student portal or a public SaaS platform as part of this revision.

### B.2 Two independent operator computers

The deployment consists of two separate operator machines:

- Operator A's computer, including the user's Lenovo laptop.
- Operator B's computer, owned and operated independently by the second operator.

Each computer runs its own Rivet application instance, local database, local workspaces, and local browser profiles.

The application must not assume both operators share one computer, one browser installation, one filesystem, or one local credential store.

The application must display the current operator identity and device identity. Every meaningful action must retain actor attribution after synchronization.

The application must remain useful when the other operator's computer is powered off or disconnected. Features that require the shared broker or an online synchronization provider must fail clearly and safely rather than silently using another identity or credential.

### B.3 Student identity and project relationship

A student is a first-class domain entity. The student identifier is stable and independent of the student's name, email address, GitHub username, or repository name.

The model must support:

- One student having multiple projects.
- One project having multiple repositories.
- A project being associated with more than one student when explicitly configured as a team project.
- A student having one verified primary GitHub account and a recorded account-change history.
- Multiple repositories belonging to the student's personal GitHub account.
- Repository ownership being distinct from Git commit author/committer identity.

At minimum, a student record should contain:

- Stable Rivet student ID.
- Display name.
- Optional contact/reference information only where operationally necessary.
- GitHub username as a mutable display value.
- Verified immutable GitHub numeric account ID.
- GitHub profile URL.
- Authorization state and granted permission summary.
- Browser-profile reference(s), which are local references and not credentials.
- Associated projects.
- Notes, deadlines and operational history.

Never use a mutable GitHub username as the sole external identity key.

### B.4 Student intake through Google Forms or CSV

Operators may import student intake data from Google Forms CSV exports or create records manually.

Allowed intake fields include student name, contact/reference details when needed, GitHub username/profile URL, project selection, and consent/contact status.

The intake process must reject or warn about fields that appear to contain passwords, recovery codes, personal access tokens, OAuth authorization codes, session cookies, or other authentication secrets.

**Never collect or store student GitHub passwords, recovery codes, personal access tokens, browser cookies, or authentication codes in Google Forms, CSV imports, Rivet forms, SQLite records, notes, logs, exports, or synchronization events.**

If a student needs to authorize API access, use the supported official GitHub authorization flow. If an operator needs a website session, the operator must sign in manually through the legitimate GitHub website UI. Rivet must not imitate or automate password submission.

## C. Shared GitHub authorization broker

**Priority: P0 — security and architecture requirement**

The two operators must use one logical shared GitHub authorization broker for brokered GitHub API and Git transport operations. This is a required security boundary, not an optional convenience.

### C.1 Broker responsibilities

The broker is the only component permitted to hold long-lived student GitHub authorization credentials.

It must:

- Authenticate Operator A and Operator B independently.
- Enforce operator, student, project, repository and operation-level authorization on every request.
- Resolve the relevant student's authorization from the validated project-to-student-to-GitHub-account relationship.
- Reject caller-supplied arbitrary token references.
- Perform GitHub API requests server-side or expose only narrowly scoped broker operations.
- Return requested data or operation results, never raw student credentials.
- Attribute every action to the initiating operator, student, project, repository, operation and timestamp.
- Support per-student authorization disablement, revocation and reauthorization.
- Apply global and per-account rate-limit controls.
- Prevent a student's authorization from being used against another student's repository unless an explicit, audited association permits it.
- Keep raw credentials out of operator databases, event streams, Cloudflare synchronization payloads, Tailscale transfers, GitHub backups, logs, diagnostics, terminals, MCP context and agent outputs.

Both operators may perform approved actions through the broker without receiving or exporting the student's raw token.

### C.2 Broker deployment and failure behavior

The broker must be a single logical authority even if its deployment changes later.

A broker hosted on one operator's computer and reachable privately through Tailscale is an acceptable initial pilot deployment if that is what the existing implementation supports. This creates an availability dependency: if the host computer is offline, brokered GitHub operations must pause or fail closed.

The app must distinguish:

- Local-only actions that remain available.
- GitHub read/write actions that require the broker.
- Synchronization actions that require Cloudflare or Tailscale.
- Website browsing actions that use the local browser profile.

Do not copy tokens to the other operator as a fallback when the broker is unavailable. Do not silently switch to a different student's authorization.

The agent must inspect the actual broker implementation and report its hosting model, authentication method, secret store, network exposure, backup/recovery procedure and failure behavior before changing it.

### C.3 Git operations through the broker

Git clone, fetch, pull and push operations that require student authorization must use a broker-backed credential helper or equivalent short-lived scoped mechanism.

Student tokens must never be written into:

- Git remote URLs.
- `.git/config`.
- Shell history.
- Command-line arguments.
- Persistent environment variables.
- Project files.
- Agent-visible files.
- Terminal transcripts or logs.

Git author and committer name/email remain explicit repository/project configuration. GitHub API authorization must not be confused with commit attribution.

### C.4 GitHub authorization lifecycle

The intended API authorization path is:

1. Operator imports or creates a student record.
2. Operator records the student's GitHub username/profile.
3. Rivet verifies the account through GitHub and stores the immutable numeric account ID.
4. Rivet initiates an official GitHub authorization flow supported by the selected integration.
5. The student completes authorization directly with GitHub; the operator does not receive the student's password.
6. The broker stores the resulting credential in a protected secret store and binds it to the verified account and student ID.
7. Rivet displays authorization status, permission summary and last-checked time.
8. Revocation, reauthorization or account reassignment is explicit and audited.

The precise choice of GitHub App user authorization, OAuth App, or a supported combination must be validated against the operations required, especially personal repository creation, repository administration, content writes and workflow permissions. Do not assume an authorization type supports operations that have not been tested.

## D. Persistent GitHub website browser sessions

**Priority: P0 for the clarified browser workflow**

Rivet needs a lightweight embedded browser/WebView capability for GitHub website tasks that cannot be completed adequately through native API views.

The browser is not a replacement for native repository/PR interfaces and is not the source of truth for project data.

### D.1 Per-student browser profiles

The browser must support a separate persistent browser profile for each student GitHub account that operators are authorized to access.

Each profile must have:

- A stable internal profile ID.
- A link to the relevant Rivet student ID and verified GitHub account ID.
- A human-readable label showing the student/account context.
- A dedicated local browser storage partition/profile directory.
- Persistent website session state across Rivet restarts on that same operator computer, subject to GitHub session expiry and user sign-out.
- An explicit sign-in/sign-out action.
- A visible session state: not configured, signed out, signed in/usable, expired or needs attention, and unknown.
- A last-used timestamp.
- A clear indication of which student profile is currently active.

The operator must be able to select a student/project and open the associated GitHub website session without accidentally reusing the previous student's browser state.

A profile must never be silently shared between two different student accounts. If a profile is linked to the wrong account, the UI must require an explicit correction and audit the change.

### D.2 Manual login only

Operators manually sign in through the real GitHub website UI inside the browser profile or through an explicitly supported external-browser handoff.

Rivet must not:

- Ask operators to type student passwords into Rivet-owned credential forms.
- Automate GitHub password entry or submit login forms programmatically.
- Circumvent multi-factor authentication, device checks, CAPTCHA or GitHub security controls.
- Inject API tokens, passwords or authorization codes into page scripts.
- Scrape or extract browser cookies.
- Export cookies or session databases.
- Present a website session as proof that API authorization is available.
- Present an API token as proof that a website session exists.

OAuth/API authorization and a GitHub website session are separate capabilities with separate status indicators.

### D.3 Browser storage security

Browser session data is sensitive authentication material.

- Store each profile in a separate local storage partition.
- Restrict profile files to the local OS user and use platform-supported protection where available.
- Do not store profile contents in ordinary SQLite project records.
- Do not include profile contents in diagnostic bundles, exports, backups, logs or agent context.
- Do not send cookies or browser profile files through Cloudflare, Tailscale file synchronization, GitHub backups, event payloads or MCP.
- Do not copy a browser profile from one operator's machine to the other.
- Do not expose profile directories through the project workspace or terminal by default.
- Provide a clear local profile reset/sign-out action with a warning that it may end the website session.

The application may synchronize only non-secret browser metadata such as profile ID, student association, operator/device ownership, and last-known status. It must not synchronize the authentication state itself.

### D.4 Two-machine browser behavior

Each operator computer maintains its own local browser profiles.

For example, Operator A may have a persistent website session for Student 024 on Operator A's computer. Operator B may independently establish a session for the same student on Operator B's computer. These are two distinct local sessions and may require separate manual sign-in.

Rivet must not promise that a website login performed on one computer automatically logs in the other computer.

**A shared remote browser host, remote desktop browser, browser streaming, or cross-device cookie/session replication is not approved by this PRD.** Do not implement one as an assumed solution. If the existing code already contains such a feature, document it and leave it unchanged until the operator explicitly approves a security and deployment decision.

### D.5 Browser implementation and resource constraints

Use a platform-supported embedded WebView or lightweight browser component where practical. Do not build a new browser engine and do not introduce a full browser automation framework merely to keep sessions alive.

The user's primary development computer is a Lenovo IdeaPad Slim 5 with an AMD Ryzen 5 5500U, integrated graphics and 8 GB RAM. The second operator uses a separate computer with its own constraints. The application must remain usable on modest hardware.

Requirements:

- Do not keep dozens of WebViews alive in the background.
- Create or activate a profile on demand.
- Release inactive browser processes/resources safely.
- Keep native application views as the default for repository, PR, issue, commit and diff inspection.
- Open the embedded browser only for website-specific tasks.
- Provide an external browser fallback.
- Document platform-specific limitations and actual memory use.
- Do not claim that a WebView is non-Chromium unless verified for that platform.

## E. Synchronization architecture — preserve three distinct mechanisms

**Priority: P0 for correctness and recovery**

The existing three-mechanism synchronization design must remain distinct. Do not collapse Cloudflare, Tailscale and GitHub into one generic "sync provider", and do not describe them as three competing databases.

Each mechanism has a separate job.

### E.1 Local SQLite and event protocol — application data authority

Each operator computer owns a local SQLite database and durable event journal/outbox/inbox.

SQLite remains the local working store. The event protocol defines how shared operational changes are represented, acknowledged, replayed and reconciled.

The event protocol must retain:

- Globally unique event IDs.
- Actor and device identity.
- Entity type and entity ID.
- Project/student association.
- Operation and validated payload.
- Entity version/revision.
- Creation timestamp.
- Schema version.
- Idempotent application and duplicate detection.
- Acknowledgement/replay cursor.
- Explicit conflict detection.
- Bounded retry and observable failure state.

Do not silently use last-write-wins for meaningful conflicting edits. For two operators, use explicit conflict detection and a small resolution workflow. Do not introduce CRDTs without evidence that they are necessary.

No event may contain passwords, tokens, cookies, OAuth codes, browser profile contents, or other secret material.

### E.2 Cloudflare Workers + Durable Objects — coordination and live relay

Cloudflare remains the lightweight managed coordination/relay path.

Its responsibilities are:

- Near-real-time notification and event delivery between the two operator instances.
- WebSocket-based live updates where supported.
- Event cursor/replay coordination where configured.
- Small operational metadata and event envelopes only.
- Helping an operator discover pending shared changes without requiring the other machine to be directly reachable.

Cloudflare is not:

- The local application database.
- The GitHub credential broker or credential store.
- A file-transfer service for project workspaces.
- A browser-cookie/session store.
- The authoritative source-code repository.

Implement bounded retention and document current service limits, pricing and failure behavior. Do not assume free usage is unlimited or permanent.

### E.3 Tailscale — private peer connectivity and direct reconciliation transport

Tailscale remains the private encrypted network path between operator computers and any approved private broker host.

Its responsibilities are:

- Private peer connectivity.
- Direct peer-to-peer communication where possible.
- Transfer/reconciliation of suitable non-secret operational data when configured.
- Private access to the shared broker if it is hosted on an operator-controlled machine.
- Handling peer-unavailable and DERP-relay fallback conditions.

Tailscale is transport, not the database, event authority, credential store or browser-session synchronization mechanism.

Do not assume both computers are online or directly connected at all times. Offline events must remain queued locally.

### E.4 GitHub — source-code authority and versioned recovery

GitHub remains authoritative for repository source code and Git history.

For Rivet operational data, GitHub may store selected versioned backup/export snapshots and relevant project artifacts.

GitHub is also a source of repository activity through webhooks and incremental API polling.

GitHub is not:

- A transactional database for Rivet.
- A per-keystroke or live application-state synchronization mechanism.
- A store for broker secrets or browser cookies.
- A replacement for the local event journal.

### E.5 Authority map

| Data or capability | Authority / owner | Permitted transport |
|---|---|---|
| Local operational working state | Local SQLite on each operator machine | Event protocol through Cloudflare/Tailscale |
| Shared operational changes | Versioned event protocol with explicit reconciliation | Cloudflare relay and/or Tailscale peer path |
| Student GitHub authorization credentials | Shared authorization broker | Broker's protected secret store only |
| Browser website session cookies/profile | Local browser profile on each operator device | No cross-device synchronization |
| Source code and Git history | Git repository on GitHub | Git protocol; optional suitable peer transfer |
| Selected operational recovery snapshots | Versioned GitHub backup/export repository | Explicit backup/export process |
| GitHub repository activity | GitHub | Webhooks and incremental API polling |

### E.6 Provider failure behavior

The application must report provider health separately:

- Cloudflare relay unavailable.
- Tailscale peer unavailable.
- GitHub unavailable or rate-limited.
- Shared authorization broker unavailable.
- Local database/storage error.

A failure in one provider must not be mislabeled as a failure in another.

Examples:

- Cloudflare unavailable: queue operational events and attempt the configured Tailscale path; do not lose local work.
- Tailscale peer unavailable: continue locally and use Cloudflare relay where configured; otherwise queue.
- GitHub unavailable: retain local notes and events; queue GitHub-dependent operations safely.
- Broker unavailable: continue local-only work, but fail closed for brokered student GitHub API/Git operations.
- Browser session expired: show that the website session needs manual attention; do not infer that API authorization is revoked.

## F. Existing application feature preservation

All capabilities in the implemented baseline remain in scope unless explicitly prohibited or superseded here.

The implementation agent must preserve and regression-test:

1. Central operations dashboard.
2. Student and project registry.
3. GitHub repository and PR inspection.
4. Git operations and identity checks.
5. Project-scoped workspaces.
6. Integrated terminal and safe command approval.
7. PRD import, versioning and requirement traceability.
8. Shared action/review queue.
9. Activity timeline and operator handoff.
10. Deterministic project health monitoring.
11. Background jobs and bulk operations.
12. Global search and command palette.
13. Project-aware AI/MCP integration.
14. Reports and exports.
15. Backup, restore and diagnostics.
16. Local-first behavior and offline event queue.
17. Cloudflare, Tailscale and GitHub adapters.
18. Audit history and explicit destructive-operation approval.

The new broker and browser-profile requirements must integrate with these existing capabilities rather than create parallel student, repository, or identity registries.

## G. Security and isolation amendments

### G.1 Identity layers must remain distinct

Rivet must model and display these identities separately:

1. **Rivet operator identity:** which of the two operators is using the application.
2. **Student identity:** the internal student record and verified GitHub account.
3. **GitHub API authorization:** the broker-held authorization used for approved API operations.
4. **GitHub website browser session:** the local manually authenticated website profile.
5. **Git commit author/committer identity:** the configured name/email written into commits.
6. **AI agent identity/session:** the agent and its project-scoped tool permissions.

One identity layer must never be silently substituted for another.

### G.2 Project and student isolation

Before an operation, validate the full relationship:

`operator -> permission -> project -> student -> verified GitHub account -> repository`

For browser operations, also validate:

`project -> student -> browser profile -> local operator device`

The UI must show enough context to detect mistakes before consequential operations.

### G.3 Agent and MCP boundary

AI agents may receive project metadata, PRD requirements, repository information and authorized tool capabilities. They must not receive:

- Raw GitHub tokens.
- Broker secret-store access.
- Student passwords.
- Browser cookies or profile paths.
- Browser session databases.
- Unrestricted access to another project's browser profile.
- Unrestricted ability to select arbitrary student authorizations.

GitHub operations initiated by an agent must pass through the same broker policy and audit checks as operator-initiated operations. Destructive operations still require the approval rules defined in the baseline.

### G.4 Backup and recovery boundaries

Operational database backups may contain non-secret student/project metadata, event history and browser-profile references. They must not contain raw broker credentials or browser session data.

The broker's credential backup/recovery process must be separate, protected and documented. Browser website sessions are recreated through manual login if lost; they are not restored from a shared backup.

## H. UI/UX amendments

Add the following to the existing UI without replacing its navigation model.

### H.1 Student detail view

The student detail view should make the following visible:

- Stable student ID and display name.
- Verified GitHub username/profile and immutable account identity (where useful).
- Authorization status and granted permissions.
- Associated projects and repositories.
- Browser profile status on the current operator device.
- Recent activity and audit history.
- Actions to start authorization, reauthorize, revoke/disable access, open browser profile, or inspect repositories, subject to permissions.

Never display token values.

### H.2 Project context header

When a project is active, show:

- Student/project identity.
- Repository owner and repository name.
- Active GitHub API authorization context.
- Active local browser profile, if one is open.
- Git branch and commit author identity.
- Current operator identity.
- Broker availability and relevant provider status.

Avoid a crowded header; details may be grouped in a compact identity/context panel.

### H.3 Browser profile picker

Provide a clear way to:

- Open the profile associated with the selected student.
- See whether that profile exists on this device.
- See whether it is signed in, signed out, expired or unknown.
- Create/initialize a local profile.
- Sign out or reset a profile.
- Switch profiles without reusing another student's cookies.

If the profile has not been configured on the current computer, explain that the operator must manually sign in on this device.

### H.4 Settings and diagnostics

Expose non-secret diagnostics for:

- Current operator and device identity.
- Broker connectivity and health.
- Cloudflare relay status.
- Tailscale peer status.
- GitHub API connectivity/rate-limit status.
- Local SQLite and event queue status.
- Browser profile inventory and local session status (never cookie contents).
- Last successful backup and last restore verification.

## I. Data model additions and migration guidance

The implementation agent must map these concepts to the existing schema before creating tables. Reuse existing entities where possible.

Candidate logical entities:

- `student`
- `student_github_identity`
- `student_authorization_reference`
- `project`
- `project_repository`
- `operator`
- `operator_device`
- `browser_profile_metadata`
- `broker_audit_event`
- `sync_event`
- `sync_peer_state`

The exact table names are implementation choices. Avoid duplicating student or repository tables if equivalent structures already exist.

### I.1 Browser profile metadata

Store only metadata such as:

- `profile_id`
- `student_id`
- `github_account_id`
- `operator_device_id`
- `local_profile_key` or opaque platform reference
- `profile_status`
- `last_used_at`
- `created_at`
- `updated_at`

Do not store cookies, tokens, passwords, browser local-storage contents or profile database bytes in SQLite.

### I.2 Broker references

Operator databases may store an opaque broker-side authorization reference and non-secret status metadata. Such references must not be sufficient to retrieve a credential without broker authentication and policy checks.

Never replicate broker secret material through the existing event journal.

### I.3 Migration rules

- Inspect the existing schema and migrations first.
- Produce a mapping from current schema to the logical entities above.
- Avoid destructive schema changes.
- Back up the database before migration.
- Make migrations transactional where possible.
- Preserve stable IDs, event IDs, audit records, repository links and requirement history.
- Test upgrade from the currently implemented database.
- Test rollback or documented recovery from a failed migration.
- Verify that old and new application versions do not corrupt shared event data during a staged rollout.

## J. Acceptance criteria for this revision

### J.1 Two-operator deployment

- Operator A and Operator B can sign into Rivet independently.
- Both see the same shared student/project operational records after synchronization.
- Each action retains the correct operator and device attribution.
- Either operator can continue local work while the other computer is offline.
- No shared application login is required.

### J.2 Student and repository identity

- A student has a stable Rivet ID.
- A GitHub username is verified against the correct immutable account identity.
- Multiple projects and repositories can be associated with a student.
- Repository owner is shown before provisioning or consequential remote operations.
- A GitHub username change does not create a duplicate student or detach repositories.
- Account reassignment is explicit and audited.

### J.3 Shared broker

- Both operators can perform permitted GitHub API operations through the same logical broker.
- The broker resolves the correct student authorization from the project relationship.
- Neither operator client receives raw student tokens.
- A broker outage causes brokered operations to fail closed while local-only features remain usable.
- Revoking one student's authorization prevents subsequent brokered operations for that student.
- Audit records identify operator, student, project, repository, operation and outcome.
- Broker secrets do not appear in logs, events, exports, backups, terminals or agent context.

### J.4 Persistent browser sessions

- Operator A can manually sign into Student X's GitHub website profile on Operator A's computer.
- Restarting Rivet does not discard that local profile's session unless GitHub or the operator invalidates it.
- Switching to Student Y does not reuse Student X's browser cookies or local storage.
- Operator B can create a separate local profile for Student X on Operator B's computer.
- The app does not claim that Operator A's website login automatically authenticates Operator B.
- The browser session and API authorization statuses are displayed separately.
- No automated password login, cookie export, cookie sync or credential injection is present.
- Browser profile data is excluded from application event synchronization and ordinary backups.

### J.5 Three synchronization mechanisms

- Cloudflare provides the configured relay/coordination path.
- Tailscale provides private peer connectivity and the configured peer reconciliation path.
- GitHub provides source-code history, repository event sources and selected versioned recovery snapshots.
- Each provider's health and failures are shown separately.
- The event protocol is idempotent and versioned.
- Offline changes are retained and reconciled.
- Meaningful conflicts are surfaced rather than silently overwritten.
- No secret credential or browser-session material enters any of the three synchronization paths.

### J.6 Regression acceptance

All existing baseline workflows must continue to work:

- Open and inspect a project.
- Perform a safe Git operation.
- Hand off work between operators.
- Run background monitoring.
- Verify a requirement with evidence.
- Work offline and reconcile later.
- Back up and restore operational data.
- Enforce agent project isolation and approvals.

The agent must report actual test commands, results and limitations. Do not mark an acceptance criterion complete based solely on code inspection or an agent's own assertion.

## K. Implementation plan for the next agent run

This is a delta implementation plan. The baseline product is already reported as implemented; the next pass must not blindly replay its original build phases.

### Phase 0 — As-built audit and safety baseline

1. Inspect the complete repository, branches and working tree.
2. Identify the exact application version corresponding to the implemented baseline PRD.
3. Build and run the current application before changing it.
4. Inventory implemented screens, modules, database tables, migrations, services and provider adapters.
5. Map every baseline P0/P1 capability to source files and tests.
6. Inspect the current Cloudflare, Tailscale and GitHub synchronization paths and document their actual responsibilities.
7. Inspect the current GitHub authentication model and identify where credentials are stored and used.
8. Determine whether a shared broker already exists; if so, audit its trust boundary and deployment.
9. Inspect the browser/WebView implementation, profile isolation, persistence and platform limitations.
10. Produce an as-built matrix with statuses: implemented and tested, implemented but unverified, partial, missing, or unsafe.
11. Run the existing test suite and record the unmodified baseline results.
12. Create and verify a backup before schema or credential changes.

**Deliverable:** an implementation audit and migration plan. No broad refactor in this phase.

### Phase 1 — Identity and authorization correctness

1. Verify student identity and repository ownership mapping.
2. Implement or correct the shared broker boundary.
3. Ensure operator clients do not receive raw student credentials.
4. Route GitHub API and Git transport operations through the broker.
5. Enforce per-student and per-project authorization.
6. Add broker outage and revocation tests.
7. Preserve Git author/committer configuration separately.

**Exit gate:** credential custody, authorization, audit attribution and fail-closed behavior pass tests.

### Phase 2 — Local persistent browser profiles

1. Identify the supported WebView/browser component on each target platform.
2. Implement isolated per-student profile storage on each operator device.
3. Add profile-to-student/account metadata and UI status.
4. Support manual login, persistence, sign-out and local reset.
5. Verify that switching students cannot reuse the previous profile.
6. Verify that no browser cookie/profile data enters SQLite events, Cloudflare, Tailscale, GitHub backups, diagnostics or agent context.
7. Measure memory and process usage on the Lenovo 8 GB RAM target and the second operator's computer.
8. Document external-browser fallback and unsupported platform behavior.

**Exit gate:** manual login and persistence work, profiles are isolated, and no session data is synchronized.

### Phase 3 — Synchronization and recovery verification

1. Verify Cloudflare relay and event replay.
2. Verify Tailscale peer connectivity and offline/DERP fallback behavior.
3. Verify GitHub backup/export and restore.
4. Test each provider unavailable independently.
5. Test duplicate, delayed and out-of-order events.
6. Test concurrent operator edits and conflict resolution.
7. Verify that secrets and browser sessions never enter the event protocol.

**Exit gate:** offline operation, recovery, conflict handling and provider separation pass failure-injection tests.

### Phase 4 — UI integration and regression hardening

1. Add student authorization and browser-profile status to student detail.
2. Add identity context to project workspace.
3. Add broker/provider diagnostics.
4. Keep existing dashboard, project views, queue, terminal and PRD workflows intact.
5. Run all regression tests.
6. Pilot with two or three real projects before onboarding the full set.
7. Update operator documentation and recovery runbooks.

**Exit gate:** both operators can use the system without identity confusion, loss of existing features or unsafe credential handling.

## L. Mandatory agent response format before implementation

Before making code changes, the agent must return:

1. **Repository identification:** repository path, current branch, commit hash and working-tree state.
2. **Build baseline:** exact build/test commands and results.
3. **As-built matrix:** each relevant PRD requirement and its implementation status, with source file/module references.
4. **Architecture map:** current SQLite, event journal, Cloudflare, Tailscale, GitHub, broker, browser, Git, workspace and MCP components.
5. **Security findings:** credential custody, browser profile storage, cross-project isolation and operator authentication.
6. **Gap list:** only the changes needed to satisfy this revision.
7. **Migration plan:** schema changes, compatibility, backup and rollback.
8. **Phase plan:** small milestones with acceptance tests.
9. **Unresolved decisions:** only decisions that genuinely cannot be derived from the code or this PRD.

Do not start with a wholesale rewrite. Do not remove existing features. Do not assume that the previous PRD was incompletely implemented; verify it. Equally, do not assume that a feature is complete merely because it appears in the PRD.

## M. Explicit non-goals and prohibited shortcuts

The following are not authorized by this revision:

- Rebuilding the application from scratch.
- Replacing SQLite or the event protocol without a demonstrated defect and migration proposal.
- Combining Cloudflare, Tailscale and GitHub into one undifferentiated sync service.
- Treating GitHub as the transactional database.
- Copying student tokens to both operator machines.
- Storing student passwords or tokens in Google Forms or Rivet records.
- Automating GitHub password login.
- Exporting, synchronizing or backing up browser cookies.
- Sharing browser profiles by copying profile directories between machines.
- Implementing a shared remote browser host without explicit approval.
- Giving AI agents unrestricted access to student accounts, credentials or browser profiles.
- Rotating student identities to evade GitHub rate limits.
- Removing existing project-management, Git, terminal, PRD, monitoring, backup or audit features to simplify the build.
- Marking a feature complete without test evidence.

## N. Final product principle

Rivet must remain the smallest dependable internal operations system that removes repetitive work across the two operators' 40+ projects.

The next development pass is about closing the verified gaps in identity management, shared authorization, persistent local browser sessions and synchronization boundaries—not replacing the already implemented product. Preserve working functionality, keep credentials and browser sessions isolated, and require evidence for every claimed completion.
