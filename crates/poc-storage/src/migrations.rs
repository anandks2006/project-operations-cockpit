//! Versioned SQLite schema. Never edit an applied migration; add a new one.

pub struct Migration {
    pub version: u32,
    pub description: &'static str,
    pub sql: &'static str,
}

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        description: "initial operational schema",
        sql: r#"
CREATE TABLE students (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    alias TEXT,
    contact_ref TEXT,
    notes TEXT NOT NULL DEFAULT '',
    archived INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_students_name ON students(display_name);

CREATE TABLE projects (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL,
    owner_id TEXT,
    reviewer_id TEXT,
    tech_stack TEXT NOT NULL DEFAULT '[]',
    notes TEXT NOT NULL DEFAULT '',
    archived INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_projects_status ON projects(status);

CREATE TABLE project_students (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    student_id TEXT NOT NULL REFERENCES students(id) ON DELETE CASCADE,
    PRIMARY KEY (project_id, student_id)
);
CREATE INDEX idx_project_students_student ON project_students(student_id);

CREATE TABLE repositories (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    provider TEXT NOT NULL DEFAULT 'github',
    owner TEXT NOT NULL,
    name TEXT NOT NULL,
    url TEXT,
    default_branch TEXT,
    identity_ref TEXT,
    archived INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE (project_id, provider, owner, name)
);
CREATE INDEX idx_repositories_project ON repositories(project_id);

CREATE TABLE milestones (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    due_at TEXT,
    status TEXT NOT NULL DEFAULT 'open',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_milestones_due ON milestones(status, due_at);

CREATE TABLE requirements (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    priority TEXT NOT NULL,
    status TEXT NOT NULL,
    prd_version INTEGER NOT NULL DEFAULT 1,
    notes TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (project_id, id)
);
CREATE INDEX idx_requirements_status ON requirements(status);

CREATE TABLE requirement_links (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL,
    requirement_id TEXT NOT NULL,
    link_type TEXT NOT NULL,
    link_value TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (project_id, requirement_id, link_type, link_value),
    FOREIGN KEY (project_id, requirement_id)
        REFERENCES requirements(project_id, id) ON DELETE CASCADE
);
CREATE INDEX idx_requirement_links_req ON requirement_links(project_id, requirement_id);

CREATE TABLE requirement_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL,
    requirement_id TEXT NOT NULL,
    from_status TEXT NOT NULL,
    to_status TEXT NOT NULL,
    actor_id TEXT NOT NULL,
    actor_type TEXT NOT NULL,
    evidence TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_requirement_history_req ON requirement_history(project_id, requirement_id, id);

CREATE TABLE verification_records (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL,
    requirement_id TEXT NOT NULL,
    performed_by_id TEXT NOT NULL,
    performed_by_type TEXT NOT NULL,
    performed_by_name TEXT NOT NULL,
    method TEXT NOT NULL,
    evidence TEXT NOT NULL,
    created_at TEXT NOT NULL,
    FOREIGN KEY (project_id, requirement_id)
        REFERENCES requirements(project_id, id) ON DELETE CASCADE
);

CREATE TABLE prd_versions (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    content TEXT NOT NULL,
    imported_by TEXT NOT NULL,
    imported_at TEXT NOT NULL,
    PRIMARY KEY (project_id, version)
);

CREATE TABLE action_items (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    detail TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL,
    severity TEXT NOT NULL,
    status TEXT NOT NULL,
    assigned_to TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX uq_action_open_dedupe
    ON action_items(project_id, source)
    WHERE status NOT IN ('resolved', 'dismissed');
CREATE INDEX idx_actions_status ON action_items(status, severity);

CREATE TABLE handoff_notes (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    author_id TEXT NOT NULL,
    author_type TEXT NOT NULL,
    author_name TEXT NOT NULL,
    inspected TEXT NOT NULL DEFAULT '',
    found TEXT NOT NULL,
    action_taken TEXT NOT NULL DEFAULT '',
    unresolved TEXT NOT NULL DEFAULT '',
    next_step TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);
CREATE INDEX idx_notes_project ON handoff_notes(project_id, created_at DESC);

CREATE TABLE activity_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    project_id TEXT,
    actor_id TEXT NOT NULL,
    actor_type TEXT NOT NULL,
    actor_name TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    operation TEXT NOT NULL,
    summary TEXT NOT NULL,
    payload TEXT NOT NULL DEFAULT 'null',
    created_at TEXT NOT NULL
);
CREATE INDEX idx_activity_project ON activity_events(project_id, seq DESC);
CREATE INDEX idx_activity_created ON activity_events(created_at DESC);

CREATE TABLE workspaces (
    project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    local_path TEXT NOT NULL,
    remote TEXT,
    active_branch TEXT,
    git_identity_name TEXT,
    git_identity_email TEXT,
    last_opened_at TEXT,
    dev_commands TEXT NOT NULL DEFAULT '[]',
    env_refs TEXT NOT NULL DEFAULT '[]',
    toolchain_notes TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT 'unknown',
    agent_config_ref TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE github_identities (
    id TEXT PRIMARY KEY,
    operator_id TEXT NOT NULL,
    login TEXT NOT NULL,
    app_kind TEXT NOT NULL,
    credential_ref TEXT NOT NULL,
    permissions TEXT NOT NULL DEFAULT '{}',
    connected_at TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'connected'
);

CREATE TABLE event_outbox (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id TEXT NOT NULL UNIQUE,
    project_id TEXT,
    actor_id TEXT NOT NULL,
    actor_type TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    operation TEXT NOT NULL,
    payload TEXT NOT NULL,
    entity_version INTEGER NOT NULL,
    schema_version INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    synced_at TEXT,
    UNIQUE (entity_type, entity_id, entity_version)
);
CREATE INDEX idx_outbox_pending ON event_outbox(seq) WHERE synced_at IS NULL;

CREATE TABLE event_inbox (
    event_id TEXT PRIMARY KEY,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    entity_version INTEGER NOT NULL,
    payload TEXT NOT NULL,
    applied_at TEXT NOT NULL
);

CREATE TABLE event_pending (
    event_id TEXT PRIMARY KEY,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    entity_version INTEGER NOT NULL,
    envelope TEXT NOT NULL,
    received_at TEXT NOT NULL
);
CREATE INDEX idx_pending_entity ON event_pending(entity_type, entity_id, entity_version);

CREATE TABLE entity_versions (
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    PRIMARY KEY (entity_type, entity_id)
);

CREATE TABLE sync_state (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE sync_conflicts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    local_version INTEGER NOT NULL,
    incoming_version INTEGER NOT NULL,
    incoming_event_id TEXT NOT NULL,
    payload TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open',
    resolution TEXT,
    created_at TEXT NOT NULL,
    resolved_at TEXT
);

CREATE VIRTUAL TABLE search_index USING fts5(
    entity_type UNINDEXED,
    entity_id UNINDEXED,
    project_id UNINDEXED,
    title,
    body,
    tokenize = 'porter unicode61'
);
"#,
    },
    Migration {
        version: 2,
        description: "deterministic check definitions and execution records",
        sql: r#"
CREATE TABLE check_definitions (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    requires_github INTEGER NOT NULL DEFAULT 0,
    enabled INTEGER NOT NULL DEFAULT 1,
    config TEXT NOT NULL DEFAULT '{}',
    version INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE check_runs (
    id TEXT PRIMARY KEY,
    check_id TEXT NOT NULL REFERENCES check_definitions(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    result TEXT NOT NULL,
    evidence TEXT NOT NULL DEFAULT '',
    error TEXT,
    tool_version TEXT NOT NULL DEFAULT ''
);
CREATE INDEX idx_check_runs_project ON check_runs(project_id, started_at DESC);
CREATE INDEX idx_check_runs_check ON check_runs(check_id, started_at DESC);
"#,
    },
    Migration {
        version: 3,
        description: "operator accounts and authenticated sessions",
        sql: r#"
CREATE TABLE operator_accounts (
    operator_id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    password_hash TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE sessions (
    token_hash TEXT PRIMARY KEY,
    operator_id TEXT NOT NULL REFERENCES operator_accounts(operator_id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL
);
CREATE INDEX idx_sessions_operator ON sessions(operator_id);

INSERT INTO operator_accounts (operator_id, display_name, password_hash, updated_at)
VALUES
    ('operator-a', 'Operator A', NULL, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('operator-b', 'Operator B', NULL, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
"#,
    },
    Migration {
        version: 4,
        description: "durable GitHub request queue",
        sql: r#"
CREATE TABLE github_jobs (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
    payload TEXT NOT NULL DEFAULT '{}',
    status TEXT NOT NULL DEFAULT 'pending',
    priority INTEGER NOT NULL DEFAULT 100,
    attempts INTEGER NOT NULL DEFAULT 0,
    max_attempts INTEGER NOT NULL DEFAULT 3,
    last_error TEXT,
    run_after TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_github_jobs_ready ON github_jobs(status, run_after, priority);
"#,
    },
    Migration {
        version: 5,
        description: "non-secret application settings",
        sql: r#"
CREATE TABLE app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#,
    },
    Migration {
        version: 6,
        description: "transactional sync dirty markers",
        sql: r#"
CREATE TABLE sync_dirty (
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    project_id TEXT,
    changed_at TEXT NOT NULL,
    PRIMARY KEY (entity_type, entity_id)
);
CREATE TRIGGER trg_students_dirty_insert AFTER INSERT ON students BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'student', NEW.id, NULL, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'student' AND entity_id = NEW.id
    );
    UPDATE sync_dirty
    SET project_id = NULL, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'student' AND entity_id = NEW.id;
END;
CREATE TRIGGER trg_students_dirty_update AFTER UPDATE ON students BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'student', NEW.id, NULL, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'student' AND entity_id = NEW.id
    );
    UPDATE sync_dirty
    SET project_id = NULL, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'student' AND entity_id = NEW.id;
END;
CREATE TRIGGER trg_projects_dirty_insert AFTER INSERT ON projects BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'project', NEW.id, NEW.id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'project' AND entity_id = NEW.id
    );
    UPDATE sync_dirty
    SET project_id = NEW.id, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'project' AND entity_id = NEW.id;
END;
CREATE TRIGGER trg_projects_dirty_update AFTER UPDATE ON projects BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'project', NEW.id, NEW.id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'project' AND entity_id = NEW.id
    );
    UPDATE sync_dirty
    SET project_id = NEW.id, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'project' AND entity_id = NEW.id;
END;
CREATE TRIGGER trg_project_students_dirty_insert AFTER INSERT ON project_students BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'project', NEW.project_id, NEW.project_id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'project' AND entity_id = NEW.project_id
    );
    UPDATE sync_dirty
    SET project_id = NEW.project_id, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'project' AND entity_id = NEW.project_id;
END;
CREATE TRIGGER trg_project_students_dirty_delete AFTER DELETE ON project_students BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'project', OLD.project_id, OLD.project_id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'project' AND entity_id = OLD.project_id
    );
    UPDATE sync_dirty
    SET project_id = OLD.project_id, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'project' AND entity_id = OLD.project_id;
END;
CREATE TRIGGER trg_requirements_dirty_insert AFTER INSERT ON requirements BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'requirement', NEW.project_id || '/' || NEW.id, NEW.project_id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'requirement' AND entity_id = NEW.project_id || '/' || NEW.id
    );
    UPDATE sync_dirty
    SET project_id = NEW.project_id, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'requirement' AND entity_id = NEW.project_id || '/' || NEW.id;
END;
CREATE TRIGGER trg_requirements_dirty_update AFTER UPDATE ON requirements BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'requirement', NEW.project_id || '/' || NEW.id, NEW.project_id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'requirement' AND entity_id = NEW.project_id || '/' || NEW.id
    );
    UPDATE sync_dirty
    SET project_id = NEW.project_id, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'requirement' AND entity_id = NEW.project_id || '/' || NEW.id;
END;
CREATE TRIGGER trg_actions_dirty_insert AFTER INSERT ON action_items BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'action_item', NEW.id, NEW.project_id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'action_item' AND entity_id = NEW.id
    );
    UPDATE sync_dirty
    SET project_id = NEW.project_id, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'action_item' AND entity_id = NEW.id;
END;
CREATE TRIGGER trg_actions_dirty_update AFTER UPDATE ON action_items BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'action_item', NEW.id, NEW.project_id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'action_item' AND entity_id = NEW.id
    );
    UPDATE sync_dirty
    SET project_id = NEW.project_id, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'action_item' AND entity_id = NEW.id;
END;
CREATE TRIGGER trg_notes_dirty_insert AFTER INSERT ON handoff_notes BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'note', NEW.id, NEW.project_id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'note' AND entity_id = NEW.id
    );
    UPDATE sync_dirty
    SET project_id = NEW.project_id, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'note' AND entity_id = NEW.id;
END;
CREATE TRIGGER trg_notes_dirty_update AFTER UPDATE ON handoff_notes BEGIN
    INSERT INTO sync_dirty (entity_type, entity_id, project_id, changed_at)
    SELECT 'note', NEW.id, NEW.project_id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE NOT EXISTS (
        SELECT 1 FROM sync_dirty
        WHERE entity_type = 'note' AND entity_id = NEW.id
    );
    UPDATE sync_dirty
    SET project_id = NEW.project_id, changed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
    WHERE entity_type = 'note' AND entity_id = NEW.id;
END;
"#,
    },
    Migration {
        version: 7,
        description: "per-project operator access roles",
        sql: r#"

CREATE TABLE project_access (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    operator_id TEXT NOT NULL,
    role TEXT NOT NULL,
    granted_at TEXT NOT NULL,
    granted_by TEXT NOT NULL,
    PRIMARY KEY (project_id, operator_id)
);

INSERT OR IGNORE INTO project_access (project_id, operator_id, role, granted_at, granted_by)
SELECT id, owner_id, 'owner', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), 'migration'
FROM projects WHERE owner_id IS NOT NULL AND owner_id <> '';

INSERT OR IGNORE INTO project_access (project_id, operator_id, role, granted_at, granted_by)
SELECT id, reviewer_id, 'reviewer', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), 'migration'
FROM projects WHERE reviewer_id IS NOT NULL AND reviewer_id <> '';
"#,
    },
    Migration {
        version: 8,
        description: "searchable GitHub inspection cache",
        sql: r#"
CREATE TABLE github_cache (
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL,
    PRIMARY KEY (entity_type, entity_id)
);
CREATE INDEX idx_github_cache_project ON github_cache(project_id, entity_type);
"#,
    },
    Migration {
        version: 9,
        description: "bulk operation runs and operator notifications",
        sql: r#"
CREATE TABLE bulk_runs (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    status TEXT NOT NULL,
    dry_run INTEGER NOT NULL DEFAULT 0,
    requested_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE bulk_items (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES bulk_runs(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL,
    status TEXT NOT NULL,
    result TEXT,
    error TEXT,
    attempts INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_bulk_items_run ON bulk_items(run_id, status);

CREATE TABLE notifications (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT '',
    project_id TEXT,
    created_at TEXT NOT NULL,
    read_at TEXT
);
CREATE INDEX idx_notifications_unread ON notifications(read_at, created_at DESC);
"#,
    },
    Migration {
        version: 10,
        description: "agent sessions, tool-call records, and approvals",
        sql: r#"
CREATE TABLE agent_sessions (
    id TEXT PRIMARY KEY,
    agent_name TEXT NOT NULL,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    allowed_tools TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL DEFAULT 'active',
    started_at TEXT NOT NULL,
    ended_at TEXT
);
CREATE INDEX idx_agent_sessions_project ON agent_sessions(project_id, started_at DESC);

CREATE TABLE agent_tool_calls (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
    tool_name TEXT NOT NULL,
    arguments TEXT NOT NULL DEFAULT '{}',
    result_summary TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL,
    approval_id TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_agent_calls_session ON agent_tool_calls(session_id, created_at DESC);

CREATE TABLE agent_approvals (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
    tool_name TEXT NOT NULL,
    arguments TEXT NOT NULL DEFAULT '{}',
    status TEXT NOT NULL DEFAULT 'pending',
    decided_by TEXT,
    created_at TEXT NOT NULL,
    decided_at TEXT
);
CREATE INDEX idx_agent_approvals_status ON agent_approvals(status, created_at DESC);
"#,
    },
    Migration {
        version: 11,
        description: "saved attention-queue filters",
        sql: r#"
CREATE TABLE saved_filters (
    id TEXT PRIMARY KEY,
    operator_id TEXT NOT NULL,
    name TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT 'actions',
    query TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_saved_filters_operator ON saved_filters(operator_id, created_at DESC);
"#,
    },
    Migration {
        version: 12,
        description: "student GitHub identity, devices, browser-profile metadata, broker refs",
        sql: r#"
ALTER TABLE students ADD COLUMN github_username TEXT;
ALTER TABLE students ADD COLUMN github_account_id TEXT;
ALTER TABLE students ADD COLUMN github_profile_url TEXT;
ALTER TABLE students ADD COLUMN github_authorization_state TEXT NOT NULL DEFAULT 'not_configured';
ALTER TABLE students ADD COLUMN github_last_checked_at TEXT;

CREATE TABLE student_github_identity_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    student_id TEXT NOT NULL REFERENCES students(id) ON DELETE CASCADE,
    old_username TEXT,
    new_username TEXT,
    old_account_id TEXT,
    new_account_id TEXT,
    changed_by TEXT NOT NULL,
    reason TEXT,
    changed_at TEXT NOT NULL
);
CREATE INDEX idx_student_github_history ON student_github_identity_history(student_id, id);

CREATE TABLE operator_devices (
    id TEXT PRIMARY KEY,
    operator_id TEXT NOT NULL,
    device_name TEXT NOT NULL,
    created_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL
);
CREATE INDEX idx_operator_devices_operator ON operator_devices(operator_id, last_seen_at DESC);

CREATE TABLE browser_profiles (
    id TEXT PRIMARY KEY,
    student_id TEXT NOT NULL REFERENCES students(id) ON DELETE CASCADE,
    github_account_id TEXT,
    operator_device_id TEXT,
    local_profile_key TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'not_configured',
    last_used_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_browser_profiles_student ON browser_profiles(student_id, operator_device_id);

CREATE TABLE broker_authorization_refs (
    id TEXT PRIMARY KEY,
    student_id TEXT NOT NULL REFERENCES students(id) ON DELETE CASCADE,
    github_account_id TEXT NOT NULL,
    broker_ref TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    scopes TEXT NOT NULL DEFAULT '',
    last_checked_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX idx_broker_refs_student_account
    ON broker_authorization_refs(student_id, github_account_id);
"#,
    },
    Migration {
        version: 13,
        description: "originating device id on outbox events",
        sql: r#"
ALTER TABLE event_outbox ADD COLUMN device_id TEXT;
"#,
    },
    Migration {
        version: 14,
        description: "operator-confirmed browser session state (metadata only)",
        sql: r#"
ALTER TABLE browser_profiles ADD COLUMN confirmed_session_state TEXT NOT NULL DEFAULT 'unknown';
ALTER TABLE browser_profiles ADD COLUMN session_confirmed_by TEXT;
ALTER TABLE browser_profiles ADD COLUMN session_confirmed_at TEXT;
"#,
    },
    Migration {
        version: 15,
        description: "student intake status",
        sql: r#"
ALTER TABLE students ADD COLUMN intake_status TEXT;
"#,
    },
];
