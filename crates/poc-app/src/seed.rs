use chrono::{Duration, Utc};
use poc_core::actions::{ActionItem, Severity};
use poc_core::actors::Actor;
use poc_core::domain::{
    HandoffNote, Milestone, MilestoneStatus, Project, ProjectStatus, RepositoryLink, Student,
    Workspace,
};
use poc_core::ids::{
    ActionItemId, MilestoneId, NoteId, ProjectId, RepositoryId, RequirementId, StudentId,
    VerificationId,
};
use poc_core::requirements::{
    Priority, Requirement, RequirementStatus, VerificationMethod, VerificationRecord,
};
use poc_storage::{Result, Storage};
use std::path::Path;

/// Loads clearly-labelled demo records so the cockpit can be explored without
/// touching real project data. Only runs when the project registry is empty.
pub fn seed_demo_data(storage: &Storage, data_dir: &Path) -> Result<bool> {
    if !storage.list_projects(true)?.is_empty() {
        return Ok(false);
    }
    let now = Utc::now();
    let operator_a = Actor::operator_a();
    let operator_b = Actor::operator_b();

    let students = [
        Student::new(StudentId::new("student-001")?, "Maya Chen", now),
        Student::new(StudentId::new("student-002")?, "Liam Okafor", now),
        Student::new(StudentId::new("student-003")?, "Sofia Rossi", now),
        Student::new(StudentId::new("student-004")?, "Noah Kim", now),
    ];
    for student in &students {
        storage.upsert_student(student, &operator_a)?;
    }

    struct DemoProject {
        id: &'static str,
        name: &'static str,
        description: &'static str,
        status: ProjectStatus,
        students: Vec<&'static str>,
        stack: Vec<&'static str>,
        owner: &'static str,
    }
    let demos = [
        DemoProject {
            id: "proj-compiler",
            name: "Mini compiler for teaching language",
            description: "Lexer, parser and bytecode interpreter for the CS-210 teaching language.",
            status: ProjectStatus::InDevelopment,
            students: vec!["student-001"],
            stack: vec!["Rust", "Cargo", "GitHub Actions"],
            owner: "operator-a",
        },
        DemoProject {
            id: "proj-auth-service",
            name: "Campus authentication service",
            description:
                "OAuth-style login service with role-based access for the student portal prototype.",
            status: ProjectStatus::InReview,
            students: vec!["student-002", "student-003"],
            stack: vec!["TypeScript", "Node.js", "Postgres"],
            owner: "operator-b",
        },
        DemoProject {
            id: "proj-dashboard",
            name: "Analytics dashboard",
            description: "Visualizing sensor data collected by the robotics club.",
            status: ProjectStatus::Blocked,
            students: vec!["student-004"],
            stack: vec!["Python", "FastAPI", "React"],
            owner: "operator-a",
        },
        DemoProject {
            id: "proj-ml-notes",
            name: "ML notes summarizer",
            description: "Summarizes lecture notes with a small local model.",
            status: ProjectStatus::ReadyForVerification,
            students: vec!["student-001", "student-004"],
            stack: vec!["Python", "PyTorch"],
            owner: "operator-b",
        },
        DemoProject {
            id: "proj-mobile",
            name: "Library mobile app",
            description: "Flutter app for browsing and reserving library books.",
            status: ProjectStatus::Setup,
            students: vec!["student-002"],
            stack: vec!["Flutter", "Dart"],
            owner: "operator-a",
        },
    ];

    for demo in &demos {
        let mut project = Project::new(ProjectId::new(demo.id)?, demo.name, now);
        project.description = demo.description.to_string();
        project.status = demo.status;
        project.owner_id = Some(demo.owner.to_string());
        project.reviewer_id = Some(if demo.owner == "operator-a" {
            "operator-b".to_string()
        } else {
            "operator-a".to_string()
        });
        project.student_ids = demo
            .students
            .iter()
            .map(|id| StudentId::new(*id).map_err(poc_storage::StorageError::from))
            .collect::<Result<Vec<_>>>()?;
        project.tech_stack = demo.stack.iter().map(|s| s.to_string()).collect();
        storage.upsert_project(&project, &operator_a)?;

        let workspace = Workspace::new(
            project.id.clone(),
            data_dir
                .join("workspaces")
                .join(demo.id)
                .display()
                .to_string(),
            now,
        );
        storage.upsert_workspace(&workspace, &operator_a)?;
    }

    let mut requirement = Requirement::new(
        ProjectId::new("proj-compiler")?,
        RequirementId::new("CMP-001")?,
        "Lexer recognizes all tokens in the language specification",
        Priority::P0,
        1,
        now,
    );
    storage.upsert_requirement(&requirement, &operator_a)?;
    requirement.status = RequirementStatus::InDevelopment;
    storage.upsert_requirement(&requirement, &operator_a)?;

    let auth_project = ProjectId::new("proj-auth-service")?;
    let mut auth_req = Requirement::new(
        auth_project.clone(),
        RequirementId::new("AUTH-001")?,
        "Operators can sign in with individual identities",
        Priority::P0,
        1,
        now,
    );
    storage.upsert_requirement(&auth_req, &operator_a)?;
    storage.transition_requirement(
        &auth_project,
        &auth_req.id,
        RequirementStatus::Merged,
        &operator_a,
        None,
    )?;
    auth_req.status = RequirementStatus::Merged;

    let verification = VerificationRecord {
        id: VerificationId::new("ver-demo-001")?,
        project_id: auth_project.clone(),
        requirement_id: auth_req.id.clone(),
        performed_by: operator_a.clone(),
        method: VerificationMethod::TestExecution,
        evidence: "cargo test auth::identity_isolation -- 4 passed".to_string(),
        created_at: now,
    };
    let verified = storage.transition_requirement(
        &auth_project,
        &auth_req.id,
        RequirementStatus::Verified,
        &operator_a,
        Some(&verification),
    )?;
    let _ = verified;

    let mut blocked_req = Requirement::new(
        ProjectId::new("proj-dashboard")?,
        RequirementId::new("DASH-002")?,
        "Sensor ingest endpoint handles malformed payloads",
        Priority::P1,
        1,
        now,
    );
    blocked_req.status = RequirementStatus::InDevelopment;
    storage.upsert_requirement(&blocked_req, &operator_a)?;

    let action = ActionItem::new(
        ActionItemId::new("act-demo-1")?,
        ProjectId::new("proj-auth-service")?,
        "Pull request #14 awaits review",
        "github:pr_review:student-002/auth-service#14",
        Severity::High,
        now,
    );
    storage.upsert_action(&action)?;

    let action = ActionItem::new(
        ActionItemId::new("act-demo-2")?,
        ProjectId::new("proj-dashboard")?,
        "CI workflow failing on main",
        "github:check_failed:student-004/dashboard",
        Severity::Critical,
        now,
    );
    storage.upsert_action(&action)?;

    let milestone = Milestone {
        id: MilestoneId::new("ms-demo-1")?,
        project_id: ProjectId::new("proj-compiler")?,
        title: "Parser milestone review".to_string(),
        due_at: Some(now + Duration::days(3)),
        status: MilestoneStatus::Open,
        created_at: now,
        updated_at: now,
    };
    storage.upsert_milestone(&milestone)?;

    let milestone = Milestone {
        id: MilestoneId::new("ms-demo-2")?,
        project_id: ProjectId::new("proj-mobile")?,
        title: "Flutter environment ready".to_string(),
        due_at: Some(now + Duration::days(9)),
        status: MilestoneStatus::Open,
        created_at: now,
        updated_at: now,
    };
    storage.upsert_milestone(&milestone)?;

    let note = HandoffNote {
        id: NoteId::new("note-demo-1")?,
        project_id: ProjectId::new("proj-auth-service")?,
        author: operator_a.clone(),
        inspected: "PR #14, CI logs, requirements AUTH-001".to_string(),
        found: "Identity isolation test passes; reviewer comments are unaddressed.".to_string(),
        action_taken: "Left review comments and re-requested changes.".to_string(),
        unresolved: "Session expiry edge case is still open.".to_string(),
        next_step: "Operator B: confirm expiry fix, then approve.".to_string(),
        created_at: now,
    };
    storage.add_handoff_note(&note)?;

    let note = HandoffNote {
        id: NoteId::new("note-demo-2")?,
        project_id: ProjectId::new("proj-dashboard")?,
        author: operator_b.clone(),
        inspected: "Failing workflow, dependency lockfile".to_string(),
        found: "Build fails because the pinned pandas version has no wheel for this runner."
            .to_string(),
        action_taken: "Created critical attention item.".to_string(),
        unresolved: "Needs a dependency bump and a re-run.".to_string(),
        next_step: "Operator A: approve the lockfile update.".to_string(),
        created_at: now,
    };
    storage.add_handoff_note(&note)?;

    // Repositories, PRD versions and requirements make every project page
    // meaningful for exploration.
    for (index, demo) in demos.iter().enumerate() {
        let project_id = ProjectId::new(demo.id)?;
        let mut repository = RepositoryLink::new(
            RepositoryId::generate(),
            project_id.clone(),
            format!("student-{:03}", index + 1),
            demo.id,
            now,
        );
        repository.url = Some(format!(
            "https://github.com/student-{:03}/{}",
            index + 1,
            demo.id
        ));
        repository.default_branch = Some("main".to_string());
        storage.upsert_repository(&repository, &operator_a)?;

        storage.save_prd_version(
            &project_id,
            &format!(
                "# PRD for {}\n\n### 7.1 Core flow\n\n**Priority: P0**\n\nUsers can complete the primary workflow.\n\n### 7.2 Review flow\n\n**Priority: P1**\n\nWork is reviewable before submission.\n",
                demo.name
            ),
            &operator_a,
        )?;

        for number in 1..=2u32 {
            let mut requirement = Requirement::new(
                project_id.clone(),
                RequirementId::new(format!("REQ-{number:03}"))?,
                format!("{} requirement {number}", demo.name),
                if number == 1 {
                    Priority::P0
                } else {
                    Priority::P1
                },
                1,
                now,
            );
            if index % 2 == 0 && number == 1 {
                requirement.status = RequirementStatus::InDevelopment;
            }
            storage.upsert_requirement(&requirement, &operator_a)?;
        }
    }

    // Agent approval, bulk run and notification so Automations is populated.
    let compilation_project = ProjectId::new("proj-compiler")?;
    let auth_project = ProjectId::new("proj-auth-service")?;
    let session = storage.create_agent_session(
        "demo-agent",
        &compilation_project,
        &[
            "project_context".to_string(),
            "add_handoff_note".to_string(),
        ],
    )?;
    let _ = storage.create_or_get_pending_approval(
        &session.id,
        "add_handoff_note",
        &serde_json::json!({ "found": "Demo approval created by seed data" }),
    )?;
    let _ = storage.create_bulk_run(
        "checks",
        &[compilation_project.clone(), auth_project],
        "operator-a",
    )?;
    let _ = storage.create_notification(
        "demo",
        "Demo workspace is ready",
        "Seeded data for exploring the cockpit.",
        Some(&compilation_project),
    )?;

    Ok(true)
}
