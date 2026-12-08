//! External-system adapters for Project Operations Cockpit.
//!
//! Every integration is behind an interface so providers can be replaced:
//! GitHub inspection, Git operations, OS credential storage, and workspace
//! isolation. Secrets never cross these boundaries as plain strings.

pub mod error;
pub mod git;
pub mod github;
pub mod github_http;
pub mod github_oauth;
pub mod relay;
pub mod secrets;
pub mod workspace;

pub use error::{CredentialError, GitError, GithubError, WorkspaceError};
pub use git::{
    CliGitEngine, CommitOutcome, ConfirmedOperation, GitEngine, GitIdentity, GitRepoState,
};
pub use github::{
    classify_response, github_error, BackoffPolicy, BranchInfo, ChangedFile, CheckRunInfo,
    CommitInfo, GithubClient, GithubFailureKind, GithubResponseMeta, IssueInfo, MockGithubClient,
    PullRequestDetail, PullRequestInfo, RepositoryInfo,
};
pub use github_http::{
    HttpGithubClient, HttpRequest, HttpResponse, HttpTransport, RateLimitState, UreqTransport,
};
pub use github_oauth::{DeviceCode, DeviceFlowClient, PollOutcome};
pub use relay::{RelayClient, RelayError, RelayNotice};
pub use secrets::{CredentialStore, KeyringCredentialStore, MemoryCredentialStore, Secret};
pub use workspace::{
    assert_project_isolation, validate_bindings, validate_bindings_with_existence, WorkspaceBinding,
};
