use poc_core::ids::ProjectId;
use poc_storage::{Storage, StorageError};

fn csv_field(value: &str) -> String {
    if value.contains(',') || value.contains('"') || value.contains('\n') || value.contains('\r') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn csv_row(fields: &[String]) -> String {
    fields
        .iter()
        .map(|field| csv_field(field))
        .collect::<Vec<_>>()
        .join(",")
        + "\n"
}

/// Per-project operational report in Markdown, with the time it was generated
/// and a deterministic submission-readiness checklist.
pub fn project_report(storage: &Storage, project_id: &ProjectId) -> Result<String, StorageError> {
    let project = storage
        .get_project(project_id)?
        .ok_or_else(|| StorageError::NotFound {
            entity: "project",
            id: project_id.to_string(),
        })?;
    let requirements = storage.list_requirements(project_id)?;
    let actions = storage.list_actions(None, Some(project_id), 100)?;
    let checks = storage.latest_check_runs(project_id)?;
    let milestones = storage.list_milestones(project_id)?;
    let notes = storage.list_handoff_notes(project_id, 5)?;
    let repositories = storage.list_repositories(project_id)?;
    let workspace = storage.get_workspace(project_id)?;
    let generated_at = chrono::Utc::now();

    let mut out = String::new();
    out.push_str(&format!("# Project report: {}\n\n", project.name));
    out.push_str(&format!(
        "- Project ID: `{}`\n- Status: **{}**\n- Owner: {}\n- Reviewer: {}\n- Students: {}\n- Generated: {}\n\n",
        project.id,
        project.status,
        project.owner_id.as_deref().unwrap_or("unassigned"),
        project.reviewer_id.as_deref().unwrap_or("unassigned"),
        if project.student_ids.is_empty() {
            "none".to_string()
        } else {
            project.student_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(", ")
        },
        generated_at.to_rfc3339(),
    ));
    out.push_str("> This report reflects local records at generation time. GitHub-derived data may be older; check the freshness shown in the app.\n\n");

    out.push_str("## Repository and workspace\n\n");
    if repositories.is_empty() {
        out.push_str("- No repository linked.\n");
    }
    for repository in &repositories {
        out.push_str(&format!(
            "- Repository: `{}`{} (identity: {})\n",
            repository.full_name(),
            repository
                .url
                .as_deref()
                .map(|url| format!(" — {url}"))
                .unwrap_or_default(),
            repository.identity_ref.as_deref().unwrap_or("none"),
        ));
    }
    match &workspace {
        Some(workspace) => {
            out.push_str(&format!(
                "- Workspace: `{}`\n- Branch: {}\n- Git identity: {} {}\n- Workspace state: {}\n",
                workspace.local_path,
                workspace.active_branch.as_deref().unwrap_or("–"),
                workspace.git_identity_name.as_deref().unwrap_or("–"),
                workspace
                    .git_identity_email
                    .as_deref()
                    .map(|email| format!("<{email}>"))
                    .unwrap_or_default(),
                workspace.state.as_str(),
            ));
        }
        None => out.push_str("- Workspace: not configured.\n"),
    }
    out.push('\n');

    out.push_str("## Requirements\n\n");
    if requirements.is_empty() {
        out.push_str("- No requirements tracked.\n\n");
    } else {
        let mut counts = std::collections::BTreeMap::new();
        for requirement in &requirements {
            *counts
                .entry(requirement.status.as_str().to_string())
                .or_insert(0) += 1;
        }
        for (status, count) in counts {
            out.push_str(&format!("- {}: {count}\n", status.replace('_', " ")));
        }
        out.push_str("\n| ID | Title | Priority | Status |\n| --- | --- | --- | --- |\n");
        for requirement in &requirements {
            out.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                requirement.id,
                requirement.title.replace('|', "\\|"),
                requirement.priority,
                requirement.status
            ));
        }
        out.push('\n');
    }

    out.push_str("## Attention queue\n\n");
    let open_actions: Vec<_> = actions
        .iter()
        .filter(|action| !action.status.is_closed())
        .collect();
    if open_actions.is_empty() {
        out.push_str("- No open items.\n\n");
    } else {
        for action in open_actions {
            out.push_str(&format!(
                "- [{}] {} (`{}`, {})\n",
                action.severity.as_str(),
                action.title,
                action.source,
                action.status.as_str()
            ));
        }
        out.push('\n');
    }

    out.push_str("## Latest checks\n\n");
    if checks.is_empty() {
        out.push_str("- No checks have run yet.\n\n");
    } else {
        out.push_str("| Check | Result | Evidence | Last run |\n| --- | --- | --- | --- |\n");
        for run in &checks {
            out.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                run.check_id,
                run.result.as_str(),
                run.evidence.replace('|', "\\|"),
                run.started_at.to_rfc3339()
            ));
        }
        out.push('\n');
    }

    out.push_str("## Milestones\n\n");
    if milestones.is_empty() {
        out.push_str("- None configured.\n\n");
    } else {
        for milestone in &milestones {
            let overdue = milestone
                .due_at
                .map(|due| {
                    due < generated_at
                        && milestone.status == poc_core::domain::MilestoneStatus::Open
                })
                .unwrap_or(false);
            out.push_str(&format!(
                "- {}: {} ({}){}\n",
                milestone.title,
                milestone
                    .due_at
                    .map(|due| due.to_rfc3339())
                    .unwrap_or_else(|| "no due date".to_string()),
                milestone.status.as_str(),
                if overdue { " **OVERDUE**" } else { "" }
            ));
        }
        out.push('\n');
    }

    out.push_str("## Recent handoff notes\n\n");
    if notes.is_empty() {
        out.push_str("- None.\n\n");
    } else {
        for note in &notes {
            out.push_str(&format!(
                "- **{}** ({}): {} Next: {}\n",
                note.author.display_name,
                note.created_at.to_rfc3339(),
                note.found,
                if note.next_step.is_empty() {
                    "–"
                } else {
                    &note.next_step
                }
            ));
        }
        out.push('\n');
    }

    out.push_str("## Submission readiness (deterministic)\n\n");
    let unverified = requirements
        .iter()
        .filter(|requirement| {
            requirement.status != poc_core::requirements::RequirementStatus::Verified
        })
        .count();
    let open_critical = actions
        .iter()
        .filter(|action| {
            !action.status.is_closed()
                && matches!(
                    action.severity,
                    poc_core::actions::Severity::Critical | poc_core::actions::Severity::High
                )
        })
        .count();
    let failing_checks = checks
        .iter()
        .filter(|run| run.result == poc_storage::CheckResult::Fail)
        .count();
    let overdue = milestones
        .iter()
        .filter(|milestone| {
            milestone.status == poc_core::domain::MilestoneStatus::Open
                && milestone
                    .due_at
                    .map(|due| due < generated_at)
                    .unwrap_or(false)
        })
        .count();
    let checklist = [
        (
            "PRD imported",
            !storage.list_prd_versions(project_id)?.is_empty(),
        ),
        ("Requirements tracked", !requirements.is_empty()),
        (
            "All requirements verified",
            !requirements.is_empty() && unverified == 0,
        ),
        ("No open high/critical attention items", open_critical == 0),
        ("Workspace configured", workspace.is_some()),
        ("No failing checks", failing_checks == 0),
        ("No overdue milestones", overdue == 0),
    ];
    for (label, ok) in checklist {
        out.push_str(&format!("- [{}] {}\n", if ok { "x" } else { " " }, label));
    }
    out.push_str(&format!(
        "\nCounts: {} unverified requirement(s), {} high/critical open item(s), {} failing check(s), {} overdue milestone(s).\n",
        unverified, open_critical, failing_checks, overdue
    ));

    Ok(out)
}

pub fn requirements_csv(
    storage: &Storage,
    project_id: Option<&ProjectId>,
) -> Result<String, StorageError> {
    let projects = match project_id {
        Some(id) => vec![storage
            .get_project(id)?
            .ok_or_else(|| StorageError::NotFound {
                entity: "project",
                id: id.to_string(),
            })?],
        None => storage.list_projects(true)?,
    };
    let mut out = csv_row(&[
        "project_id".into(),
        "requirement_id".into(),
        "title".into(),
        "priority".into(),
        "status".into(),
        "prd_version".into(),
        "updated_at".into(),
    ]);
    for project in projects {
        for requirement in storage.list_requirements(&project.id)? {
            out.push_str(&csv_row(&[
                project.id.to_string(),
                requirement.id.to_string(),
                requirement.title,
                requirement.priority.to_string(),
                requirement.status.to_string(),
                requirement.prd_version.to_string(),
                requirement.updated_at.to_rfc3339(),
            ]));
        }
    }
    Ok(out)
}

pub fn deadlines_csv(storage: &Storage) -> Result<String, StorageError> {
    let mut out = csv_row(&[
        "project_id".into(),
        "milestone_id".into(),
        "title".into(),
        "due_at".into(),
        "status".into(),
        "overdue".into(),
    ]);
    let now = chrono::Utc::now();
    for project in storage.list_projects(true)? {
        for milestone in storage.list_milestones(&project.id)? {
            let overdue = milestone.status == poc_core::domain::MilestoneStatus::Open
                && milestone.due_at.map(|due| due < now).unwrap_or(false);
            out.push_str(&csv_row(&[
                project.id.to_string(),
                milestone.id.to_string(),
                milestone.title,
                milestone
                    .due_at
                    .map(|due| due.to_rfc3339())
                    .unwrap_or_default(),
                milestone.status.as_str().to_string(),
                overdue.to_string(),
            ]));
        }
    }
    Ok(out)
}

pub fn activity_csv(storage: &Storage, limit: usize) -> Result<String, StorageError> {
    let mut out = csv_row(&[
        "created_at".into(),
        "project_id".into(),
        "actor_id".into(),
        "actor_type".into(),
        "entity_type".into(),
        "entity_id".into(),
        "operation".into(),
        "summary".into(),
    ]);
    for event in storage.list_activity(limit, None)? {
        out.push_str(&csv_row(&[
            event.created_at.to_rfc3339(),
            event
                .project_id
                .map(|id| id.to_string())
                .unwrap_or_default(),
            event.actor.id,
            event.actor.actor_type.as_str().to_string(),
            event.entity_type,
            event.entity_id,
            event.operation,
            event.summary,
        ]));
    }
    Ok(out)
}
