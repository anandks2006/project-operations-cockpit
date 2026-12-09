use crate::error::WorkspaceError;
use poc_core::ids::ProjectId;
use std::path::{Component, Path, PathBuf};

/// Maps a project to its local working directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceBinding {
    pub project_id: ProjectId,
    pub path: PathBuf,
}

impl WorkspaceBinding {
    pub fn new(project_id: ProjectId, path: impl Into<PathBuf>) -> Self {
        Self {
            project_id,
            path: path.into(),
        }
    }
}

fn normalize(path: &Path) -> PathBuf {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return canonical;
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    // A new workspace can sit below an existing symlink or junction. Resolve
    // the deepest existing ancestor before comparing the missing suffix.
    let (mut normalized, suffix) = absolute
        .ancestors()
        .skip(1)
        .find_map(|ancestor| {
            let canonical = std::fs::canonicalize(ancestor).ok()?;
            let suffix = absolute.strip_prefix(ancestor).ok()?;
            Some((canonical, suffix))
        })
        .unwrap_or_else(|| (PathBuf::new(), absolute.as_path()));
    for component in suffix.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Validates that every project has a distinct, non-overlapping workspace.
/// Overlap is rejected because one project's workspace must never contain
/// another project's files or credentials.
pub fn validate_bindings(bindings: &[WorkspaceBinding]) -> Result<(), WorkspaceError> {
    validate_bindings_inner(bindings, false)
}

/// Same as [`validate_bindings`], and additionally requires directories to
/// exist on disk.
pub fn validate_bindings_with_existence(
    bindings: &[WorkspaceBinding],
) -> Result<(), WorkspaceError> {
    validate_bindings_inner(bindings, true)
}

fn validate_bindings_inner(
    bindings: &[WorkspaceBinding],
    require_exists: bool,
) -> Result<(), WorkspaceError> {
    let normalized: Vec<(String, PathBuf)> = bindings
        .iter()
        .map(|binding| {
            if binding.path.as_os_str().is_empty() {
                return Err(WorkspaceError::EmptyPath(binding.project_id.to_string()));
            }
            Ok((binding.project_id.to_string(), normalize(&binding.path)))
        })
        .collect::<Result<_, _>>()?;

    for (index, (project, path)) in normalized.iter().enumerate() {
        if require_exists && !path.exists() {
            return Err(WorkspaceError::Missing {
                project: project.clone(),
                path: path.display().to_string(),
            });
        }
        for (other_project, other_path) in normalized.iter().skip(index + 1) {
            if path == other_path {
                return Err(WorkspaceError::DuplicatePath {
                    project: project.clone(),
                    other: other_project.clone(),
                    path: path.display().to_string(),
                });
            }
            if path.starts_with(other_path) || other_path.starts_with(path) {
                return Err(WorkspaceError::OverlappingPaths {
                    project: project.clone(),
                    path: path.display().to_string(),
                    other: other_project.clone(),
                    other_path: other_path.display().to_string(),
                });
            }
        }
    }
    Ok(())
}

/// Checks that a path being operated on belongs to the expected project.
pub fn assert_project_isolation(
    bindings: &[WorkspaceBinding],
    project_id: &ProjectId,
    target: &Path,
) -> Result<(), WorkspaceError> {
    let target = normalize(target);
    let own = bindings
        .iter()
        .find(|binding| &binding.project_id == project_id)
        .map(|binding| normalize(&binding.path))
        .ok_or_else(|| WorkspaceError::Missing {
            project: project_id.to_string(),
            path: target.display().to_string(),
        })?;
    if !target.starts_with(&own) {
        return Err(WorkspaceError::OverlappingPaths {
            project: project_id.to_string(),
            path: own.display().to_string(),
            other: "requested-path".to_string(),
            other_path: target.display().to_string(),
        });
    }
    for binding in bindings
        .iter()
        .filter(|binding| &binding.project_id != project_id)
    {
        let other = normalize(&binding.path);
        if own.starts_with(&other) || other.starts_with(&own) {
            return Err(WorkspaceError::OverlappingPaths {
                project: project_id.to_string(),
                path: own.display().to_string(),
                other: binding.project_id.to_string(),
                other_path: other.display().to_string(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_workspaces_are_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("project-a");
        let b = dir.path().join("project-b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let bindings = vec![
            WorkspaceBinding::new(ProjectId::new("proj-a").unwrap(), &a),
            WorkspaceBinding::new(ProjectId::new("proj-b").unwrap(), &b),
        ];
        validate_bindings_with_existence(&bindings).unwrap();
    }

    #[test]
    fn duplicate_and_nested_paths_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();

        let duplicate = vec![
            WorkspaceBinding::new(ProjectId::new("proj-a").unwrap(), &root),
            WorkspaceBinding::new(ProjectId::new("proj-b").unwrap(), &root),
        ];
        assert!(matches!(
            validate_bindings(&duplicate),
            Err(WorkspaceError::DuplicatePath { .. })
        ));

        let overlapping = vec![
            WorkspaceBinding::new(ProjectId::new("proj-a").unwrap(), &root),
            WorkspaceBinding::new(ProjectId::new("proj-b").unwrap(), &nested),
        ];
        assert!(matches!(
            validate_bindings(&overlapping),
            Err(WorkspaceError::OverlappingPaths { .. })
        ));
    }

    #[test]
    fn missing_directories_are_reported_when_required() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        let bindings = vec![WorkspaceBinding::new(
            ProjectId::new("proj-a").unwrap(),
            &missing,
        )];
        validate_bindings(&bindings).unwrap();
        assert!(matches!(
            validate_bindings_with_existence(&bindings),
            Err(WorkspaceError::Missing { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn missing_paths_under_a_symlink_use_the_existing_ancestor() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("existing");
        let alias = dir.path().join("alias");
        std::fs::create_dir(&existing).unwrap();
        std::os::unix::fs::symlink(&existing, &alias).unwrap();
        let project = ProjectId::new("proj-b").unwrap();
        let target = alias.join("new-checkout");
        let bindings = [
            WorkspaceBinding::new(ProjectId::new("proj-a").unwrap(), &existing),
            WorkspaceBinding::new(project.clone(), &target),
        ];
        assert!(matches!(
            validate_bindings(&bindings),
            Err(WorkspaceError::OverlappingPaths { .. })
        ));
        assert!(matches!(
            assert_project_isolation(&bindings, &project, &target),
            Err(WorkspaceError::OverlappingPaths { .. })
        ));
    }

    #[test]
    fn cross_project_paths_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let bindings = vec![
            WorkspaceBinding::new(ProjectId::new("proj-a").unwrap(), &a),
            WorkspaceBinding::new(ProjectId::new("proj-b").unwrap(), &b),
        ];
        assert_project_isolation(&bindings, &ProjectId::new("proj-a").unwrap(), &a).unwrap();
        assert!(
            assert_project_isolation(&bindings, &ProjectId::new("proj-a").unwrap(), &b).is_err()
        );
    }
}
