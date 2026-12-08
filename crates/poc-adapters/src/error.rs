use thiserror::Error;

#[derive(Debug, Error)]
pub enum GithubError {
    #[error("GitHub authentication failed: {message}")]
    Authentication { message: String },
    #[error("GitHub authorization/permission failure: {message}")]
    Authorization { message: String },
    #[error("GitHub primary rate limit reached{retry_hint}")]
    PrimaryRateLimit { retry_hint: String },
    #[error("GitHub secondary rate limit reached{retry_hint}")]
    SecondaryRateLimit { retry_hint: String },
    #[error("network failure talking to GitHub: {message}")]
    Network { message: String },
    #[error("GitHub repository not found or inaccessible: {message}")]
    NotFound { message: String },
    #[error("GitHub service failure: {message}")]
    Service { message: String },
    #[error("GitHub request failed with status {status}: {message}")]
    Other { status: u16, message: String },
}

#[derive(Debug, Error)]
pub enum GitError {
    #[error("git command failed: {0}")]
    Command(String),
    #[error("not a git repository: {0}")]
    NotARepository(String),
    #[error("working tree has uncommitted changes in {0}; refusing the operation")]
    DirtyWorkingTree(String),
    #[error("git identity mismatch: expected {expected}, found {found}")]
    IdentityMismatch { expected: String, found: String },
    #[error("remote mismatch: expected {expected}, found {found}")]
    RemoteMismatch { expected: String, found: String },
    #[error("branch does not exist: {0}")]
    BranchMissing(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("destructive operation requires explicit confirmation")]
    ConfirmationRequired,
}

#[derive(Debug, Error)]
pub enum CredentialError {
    #[error("credential store unavailable: {0}")]
    Unavailable(String),
    #[error("credential not found for {0}")]
    NotFound(String),
    #[error("credential store error: {0}")]
    Store(String),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum WorkspaceError {
    #[error("workspace path is empty for project {0}")]
    EmptyPath(String),
    #[error("project {project} has the same workspace path as project {other}: {path}")]
    DuplicatePath {
        project: String,
        other: String,
        path: String,
    },
    #[error(
        "workspace paths overlap: project {project} ({path}) and project {other} ({other_path})"
    )]
    OverlappingPaths {
        project: String,
        path: String,
        other: String,
        other_path: String,
    },
    #[error("workspace path for project {project} does not exist: {path}")]
    Missing { project: String, path: String },
}
