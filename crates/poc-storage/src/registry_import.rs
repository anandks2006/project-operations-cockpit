//! Registry import/export. The bundle is domain-shaped (not a database dump)
//! so it can move between machines and remain readable as it evolves.

use crate::db::Storage;
use crate::error::{Result, StorageError};
use chrono::{DateTime, Utc};
use poc_core::actors::Actor;
use poc_core::domain::{Milestone, Project, RepositoryLink, Student};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const REGISTRY_FORMAT: &str = "poc-registry-v1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegistryBundle {
    pub format: String,
    pub exported_at: DateTime<Utc>,
    pub students: Vec<Student>,
    pub projects: Vec<Project>,
    pub repositories: Vec<RepositoryLink>,
    pub milestones: Vec<Milestone>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    /// Insert missing records only.
    Merge,
    /// Insert missing records and overwrite existing ones.
    Overwrite,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportCounts {
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryImportReport {
    pub dry_run: bool,
    pub mode: ImportMode,
    pub students: ImportCounts,
    pub projects: ImportCounts,
    pub repositories: ImportCounts,
    pub milestones: ImportCounts,
    pub errors: Vec<String>,
}

impl Storage {
    /// Full registry bundle: students, projects (with links), repositories,
    /// and milestones. Requirement content moves through PRD import instead.
    pub fn export_registry(&self) -> Result<RegistryBundle> {
        let projects = self.list_projects(true)?;
        let mut repositories = Vec::new();
        let mut milestones = Vec::new();
        for project in &projects {
            repositories.extend(self.list_repositories(&project.id)?);
            milestones.extend(self.list_milestones(&project.id)?);
        }
        Ok(RegistryBundle {
            format: REGISTRY_FORMAT.to_string(),
            exported_at: Utc::now(),
            students: self.list_students(true)?,
            projects,
            repositories,
            milestones,
        })
    }

    /// Imports a bundle. `dry_run` computes the same report without writing.
    /// Foreign-key targets are validated first and reported per record.
    pub fn import_registry(
        &self,
        bundle: &RegistryBundle,
        mode: ImportMode,
        dry_run: bool,
    ) -> Result<RegistryImportReport> {
        if bundle.format != REGISTRY_FORMAT {
            return Err(StorageError::InvalidState(format!(
                "unsupported registry bundle format `{}`",
                bundle.format
            )));
        }
        let actor = Actor::automation("registry-import");
        let mut report = RegistryImportReport {
            dry_run,
            mode,
            students: ImportCounts::default(),
            projects: ImportCounts::default(),
            repositories: ImportCounts::default(),
            milestones: ImportCounts::default(),
            errors: Vec::new(),
        };

        let mut known_students: HashSet<String> = self
            .list_students(true)?
            .into_iter()
            .map(|student| student.id.to_string())
            .collect();
        for student in &bundle.students {
            let exists = known_students.contains(student.id.as_str());
            if exists && mode == ImportMode::Merge {
                report.students.skipped += 1;
                continue;
            }
            if !dry_run {
                self.upsert_student(student, &actor)?;
            }
            if exists {
                report.students.updated += 1;
            } else {
                report.students.created += 1;
                known_students.insert(student.id.to_string());
            }
        }

        let mut known_projects: HashSet<String> = self
            .list_projects(true)?
            .into_iter()
            .map(|project| project.id.to_string())
            .collect();
        for project in &bundle.projects {
            let missing: Vec<&str> = project
                .student_ids
                .iter()
                .map(|id| id.as_str())
                .filter(|id| !known_students.contains(*id))
                .collect();
            if !missing.is_empty() {
                report.errors.push(format!(
                    "project {} references unknown students: {}",
                    project.id,
                    missing.join(", ")
                ));
                continue;
            }
            let exists = known_projects.contains(project.id.as_str());
            if exists && mode == ImportMode::Merge {
                report.projects.skipped += 1;
                continue;
            }
            if !dry_run {
                self.upsert_project(project, &actor)?;
            }
            if exists {
                report.projects.updated += 1;
            } else {
                report.projects.created += 1;
                known_projects.insert(project.id.to_string());
            }
        }

        for repository in &bundle.repositories {
            if !known_projects.contains(repository.project_id.as_str()) {
                report.errors.push(format!(
                    "repository {} references unknown project {}",
                    repository.id, repository.project_id
                ));
                continue;
            }
            let exists = self
                .list_repositories(&repository.project_id)?
                .iter()
                .any(|existing| existing.id == repository.id);
            if exists && mode == ImportMode::Merge {
                report.repositories.skipped += 1;
                continue;
            }
            if !dry_run {
                self.upsert_repository(repository, &actor)?;
            }
            if exists {
                report.repositories.updated += 1;
            } else {
                report.repositories.created += 1;
            }
        }

        for milestone in &bundle.milestones {
            if !known_projects.contains(milestone.project_id.as_str()) {
                report.errors.push(format!(
                    "milestone {} references unknown project {}",
                    milestone.id, milestone.project_id
                ));
                continue;
            }
            let exists = self
                .list_milestones(&milestone.project_id)?
                .iter()
                .any(|existing| existing.id == milestone.id);
            if exists && mode == ImportMode::Merge {
                report.milestones.skipped += 1;
                continue;
            }
            if !dry_run {
                self.upsert_milestone(milestone)?;
            }
            if exists {
                report.milestones.updated += 1;
            } else {
                report.milestones.created += 1;
            }
        }

        Ok(report)
    }
}
