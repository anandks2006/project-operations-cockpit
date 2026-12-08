use crate::error::GithubError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The distinct GitHub failure classes the product must tell apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GithubFailureKind {
    Authentication,
    Authorization,
    PrimaryRateLimit,
    SecondaryRateLimit,
    Network,
    NotFound,
    Service,
    Other,
}

impl GithubFailureKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            GithubFailureKind::Authentication => "authentication",
            GithubFailureKind::Authorization => "authorization",
            GithubFailureKind::PrimaryRateLimit => "primary_rate_limit",
            GithubFailureKind::SecondaryRateLimit => "secondary_rate_limit",
            GithubFailureKind::Network => "network",
            GithubFailureKind::NotFound => "not_found",
            GithubFailureKind::Service => "service",
            GithubFailureKind::Other => "other",
        }
    }

    /// Rate limits and transient failures are retryable; credential problems
    /// are not. A rate limit is never reported as a credential failure.
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            GithubFailureKind::PrimaryRateLimit
                | GithubFailureKind::SecondaryRateLimit
                | GithubFailureKind::Network
                | GithubFailureKind::Service
        )
    }

    pub fn is_credential_problem(&self) -> bool {
        matches!(
            self,
            GithubFailureKind::Authentication | GithubFailureKind::Authorization
        )
    }
}

/// Relevant response metadata used for classification.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GithubResponseMeta {
    pub remaining: Option<u64>,
    pub retry_after_seconds: Option<u64>,
    pub reset_at: Option<DateTime<Utc>>,
    pub message: String,
}

impl GithubResponseMeta {
    pub fn retry_hint(&self) -> String {
        if let Some(seconds) = self.retry_after_seconds {
            return format!(" (retry after {seconds}s)");
        }
        if let Some(reset) = self.reset_at {
            let wait = (reset - Utc::now()).num_seconds().max(0);
            return format!(" (resets in about {wait}s)");
        }
        String::new()
    }
}

/// Classifies an HTTP response from GitHub into a precise failure kind.
pub fn classify_response(status: u16, meta: &GithubResponseMeta) -> Option<GithubFailureKind> {
    if (200..300).contains(&status) {
        return None;
    }
    let message = meta.message.to_ascii_lowercase();
    let kind = match status {
        401 => GithubFailureKind::Authentication,
        404 => GithubFailureKind::NotFound,
        403 | 429 => {
            if meta.retry_after_seconds.is_some()
                || message.contains("secondary rate limit")
                || message.contains("abuse detection")
            {
                GithubFailureKind::SecondaryRateLimit
            } else if meta.remaining == Some(0) {
                GithubFailureKind::PrimaryRateLimit
            } else if status == 429 {
                GithubFailureKind::SecondaryRateLimit
            } else {
                GithubFailureKind::Authorization
            }
        }
        500..=599 => GithubFailureKind::Service,
        _ => GithubFailureKind::Other,
    };
    Some(kind)
}

pub fn classify_transport_error(message: &str) -> GithubError {
    GithubError::Network {
        message: message.to_string(),
    }
}

/// Converts a classified failure into a typed error carrying a retry hint.
pub fn github_error(kind: GithubFailureKind, meta: &GithubResponseMeta) -> GithubError {
    match kind {
        GithubFailureKind::Authentication => GithubError::Authentication {
            message: meta.message.clone(),
        },
        GithubFailureKind::Authorization => GithubError::Authorization {
            message: meta.message.clone(),
        },
        GithubFailureKind::PrimaryRateLimit => GithubError::PrimaryRateLimit {
            retry_hint: meta.retry_hint(),
        },
        GithubFailureKind::SecondaryRateLimit => GithubError::SecondaryRateLimit {
            retry_hint: meta.retry_hint(),
        },
        GithubFailureKind::Network => GithubError::Network {
            message: meta.message.clone(),
        },
        GithubFailureKind::NotFound => GithubError::NotFound {
            message: meta.message.clone(),
        },
        GithubFailureKind::Service => GithubError::Service {
            message: meta.message.clone(),
        },
        GithubFailureKind::Other => GithubError::Other {
            status: 0,
            message: meta.message.clone(),
        },
    }
}

/// Bounded exponential backoff with jitter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackoffPolicy {
    pub base: Duration,
    pub max: Duration,
    pub max_attempts: u32,
}

impl Default for BackoffPolicy {
    fn default() -> Self {
        Self {
            base: Duration::from_millis(500),
            max: Duration::from_secs(60),
            max_attempts: 6,
        }
    }
}

impl BackoffPolicy {
    /// Deterministic delay for a given attempt and jitter fraction in [0, 1).
    pub fn delay_for(&self, attempt: u32, jitter_fraction: f64) -> Option<Duration> {
        if attempt >= self.max_attempts {
            return None;
        }
        let exponent = 2u32.saturating_pow(attempt);
        let raw = self.base.saturating_mul(exponent).min(self.max);
        let jitter = raw.mul_f64(jitter_fraction.clamp(0.0, 1.0) * 0.25);
        Some(raw + jitter)
    }

    pub fn delay(&self, attempt: u32) -> Option<Duration> {
        use rand::Rng;
        self.delay_for(attempt, rand::thread_rng().gen_range(0.0..1.0))
    }
}

/// Repository metadata fetched through the GitHub adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryInfo {
    pub full_name: String,
    pub description: Option<String>,
    pub default_branch: String,
    pub private: bool,
    pub html_url: String,
    pub open_issues: u32,
    pub pushed_at: Option<DateTime<Utc>>,
}

/// The authenticated GitHub account and the OAuth scopes attached to its
/// token, used for permission re-inspection and authenticated identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewerInfo {
    pub login: String,
    pub name: Option<String>,
    pub scopes: Vec<String>,
    /// Immutable numeric account id from the authenticated `GET /user`.
    pub id: u64,
    pub html_url: String,
}

/// Public GitHub account identity. `id` is the immutable numeric key; the
/// login can change at any time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubUserInfo {
    pub login: String,
    pub id: u64,
    pub html_url: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchInfo {
    pub name: String,
    pub commit_sha: String,
    pub protected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestInfo {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub state: String,
    pub draft: bool,
    pub author: String,
    pub head_branch: String,
    pub base_branch: String,
    pub updated_at: DateTime<Utc>,
    pub html_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueInfo {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub author: String,
    pub labels: Vec<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    pub filename: String,
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
    pub patch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestDetail {
    pub pull: PullRequestInfo,
    pub body: String,
    pub additions: u64,
    pub deletions: u64,
    pub changed_files: Vec<ChangedFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub id: u64,
    pub author: String,
    pub body: String,
    /// File path for inline review comments; `None` for conversation comments.
    pub path: Option<String>,
    pub created_at: DateTime<Utc>,
    pub html_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitDetail {
    pub commit: CommitInfo,
    pub files: Vec<ChangedFile>,
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitInfo {
    pub sha: String,
    pub message: String,
    pub author: String,
    pub authored_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRunInfo {
    pub name: String,
    pub status: String,
    pub conclusion: Option<String>,
}

/// A narrow read-only GitHub inspection interface. The real REST client is
/// an adapter behind this trait; the mock keeps the product testable without
/// credentials or network access.
pub trait GithubClient: Send + Sync {
    fn repository(&self, owner: &str, name: &str) -> Result<RepositoryInfo, GithubError>;
    fn branches(&self, owner: &str, name: &str) -> Result<Vec<BranchInfo>, GithubError>;
    fn pull_requests(&self, owner: &str, name: &str) -> Result<Vec<PullRequestInfo>, GithubError>;
    fn issues(&self, owner: &str, name: &str) -> Result<Vec<IssueInfo>, GithubError>;
    fn pull_request(
        &self,
        owner: &str,
        name: &str,
        number: u64,
    ) -> Result<PullRequestDetail, GithubError>;
    fn pull_request_comments(
        &self,
        owner: &str,
        name: &str,
        number: u64,
    ) -> Result<Vec<ReviewComment>, GithubError>;
    fn commit(&self, owner: &str, name: &str, sha: &str) -> Result<CommitDetail, GithubError>;
    fn commits(
        &self,
        owner: &str,
        name: &str,
        limit: usize,
    ) -> Result<Vec<CommitInfo>, GithubError>;
    fn check_runs(&self, owner: &str, name: &str) -> Result<Vec<CheckRunInfo>, GithubError>;
    fn readme(&self, owner: &str, name: &str) -> Result<Option<String>, GithubError>;
    fn viewer(&self) -> Result<ViewerInfo, GithubError>;
    /// Public account lookup used to verify a student's immutable account id.
    fn user(&self, username: &str) -> Result<GithubUserInfo, GithubError>;
}

/// Deterministic mock used by tests and offline demos.
#[derive(Clone, Debug, Default)]
pub struct MockGithubClient {
    pub repository: Option<RepositoryInfo>,
    pub branches: Vec<BranchInfo>,
    pub pull_requests: Vec<PullRequestInfo>,
    pub pull_request_details: Vec<PullRequestDetail>,
    pub review_comments: Vec<ReviewComment>,
    pub commit_details: Vec<CommitDetail>,
    pub issues: Vec<IssueInfo>,
    pub commits: Vec<CommitInfo>,
    pub check_runs: Vec<CheckRunInfo>,
    pub readme: Option<String>,
    pub viewer: Option<ViewerInfo>,
    pub users: Vec<GithubUserInfo>,
    pub failure: Option<GithubFailureKind>,
}

impl MockGithubClient {
    fn check(&self) -> Result<(), GithubError> {
        match self.failure {
            Some(kind) => Err(github_error(kind, &GithubResponseMeta::default())),
            None => Ok(()),
        }
    }
}

impl GithubClient for MockGithubClient {
    fn repository(&self, _owner: &str, _name: &str) -> Result<RepositoryInfo, GithubError> {
        self.check()?;
        self.repository.clone().ok_or(GithubError::NotFound {
            message: "no mock repository configured".to_string(),
        })
    }

    fn branches(&self, _owner: &str, _name: &str) -> Result<Vec<BranchInfo>, GithubError> {
        self.check()?;
        Ok(self.branches.clone())
    }

    fn pull_requests(
        &self,
        _owner: &str,
        _name: &str,
    ) -> Result<Vec<PullRequestInfo>, GithubError> {
        self.check()?;
        Ok(self.pull_requests.clone())
    }

    fn issues(&self, _owner: &str, _name: &str) -> Result<Vec<IssueInfo>, GithubError> {
        self.check()?;
        Ok(self.issues.clone())
    }

    fn commits(
        &self,
        _owner: &str,
        _name: &str,
        limit: usize,
    ) -> Result<Vec<CommitInfo>, GithubError> {
        self.check()?;
        Ok(self.commits.iter().take(limit).cloned().collect())
    }

    fn check_runs(&self, _owner: &str, _name: &str) -> Result<Vec<CheckRunInfo>, GithubError> {
        self.check()?;
        Ok(self.check_runs.clone())
    }

    fn pull_request(
        &self,
        _owner: &str,
        _name: &str,
        number: u64,
    ) -> Result<PullRequestDetail, GithubError> {
        self.check()?;
        self.pull_request_details
            .iter()
            .find(|detail| detail.pull.number == number)
            .cloned()
            .ok_or(GithubError::NotFound {
                message: format!("no mock pull request #{number} configured"),
            })
    }

    fn pull_request_comments(
        &self,
        _owner: &str,
        _name: &str,
        _number: u64,
    ) -> Result<Vec<ReviewComment>, GithubError> {
        self.check()?;
        Ok(self.review_comments.clone())
    }

    fn commit(&self, _owner: &str, _name: &str, sha: &str) -> Result<CommitDetail, GithubError> {
        self.check()?;
        self.commit_details
            .iter()
            .find(|detail| detail.commit.sha == sha)
            .cloned()
            .ok_or(GithubError::NotFound {
                message: format!("no mock commit {sha} configured"),
            })
    }

    fn readme(&self, _owner: &str, _name: &str) -> Result<Option<String>, GithubError> {
        self.check()?;
        Ok(self.readme.clone())
    }

    fn viewer(&self) -> Result<ViewerInfo, GithubError> {
        self.check()?;
        self.viewer.clone().ok_or(GithubError::NotFound {
            message: "no mock viewer configured".to_string(),
        })
    }

    fn user(&self, username: &str) -> Result<GithubUserInfo, GithubError> {
        self.check()?;
        self.users
            .iter()
            .find(|user| user.login.eq_ignore_ascii_case(username))
            .cloned()
            .ok_or(GithubError::NotFound {
                message: format!("no mock user {username}"),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(remaining: Option<u64>, retry_after: Option<u64>) -> GithubResponseMeta {
        GithubResponseMeta {
            remaining,
            retry_after_seconds: retry_after,
            reset_at: None,
            message: String::new(),
        }
    }

    #[test]
    fn distinguishes_all_failure_classes() {
        assert_eq!(classify_response(200, &meta(None, None)), None);
        assert_eq!(
            classify_response(401, &meta(None, None)),
            Some(GithubFailureKind::Authentication)
        );
        assert_eq!(
            classify_response(403, &meta(Some(100), None)),
            Some(GithubFailureKind::Authorization)
        );
        assert_eq!(
            classify_response(403, &meta(Some(0), None)),
            Some(GithubFailureKind::PrimaryRateLimit)
        );
        assert_eq!(
            classify_response(403, &meta(Some(10), Some(30))),
            Some(GithubFailureKind::SecondaryRateLimit)
        );
        assert_eq!(
            classify_response(404, &meta(None, None)),
            Some(GithubFailureKind::NotFound)
        );
        assert_eq!(
            classify_response(503, &meta(None, None)),
            Some(GithubFailureKind::Service)
        );

        let mut secondary = meta(Some(10), None);
        secondary.message = "You have exceeded a secondary rate limit".to_string();
        assert_eq!(
            classify_response(403, &secondary),
            Some(GithubFailureKind::SecondaryRateLimit)
        );
    }

    #[test]
    fn rate_limits_are_retryable_and_not_credential_failures() {
        assert!(GithubFailureKind::PrimaryRateLimit.is_retryable());
        assert!(GithubFailureKind::SecondaryRateLimit.is_retryable());
        assert!(!GithubFailureKind::PrimaryRateLimit.is_credential_problem());
        assert!(GithubFailureKind::Authentication.is_credential_problem());
        assert!(!GithubFailureKind::Authentication.is_retryable());
        assert!(!GithubFailureKind::Authorization.is_retryable());
    }

    #[test]
    fn backoff_is_bounded_exponential_with_jitter() {
        let policy = BackoffPolicy {
            base: Duration::from_millis(100),
            max: Duration::from_millis(1000),
            max_attempts: 5,
        };
        assert_eq!(policy.delay_for(0, 0.0), Some(Duration::from_millis(100)));
        assert_eq!(policy.delay_for(1, 0.0), Some(Duration::from_millis(200)));
        assert_eq!(policy.delay_for(3, 0.0), Some(Duration::from_millis(800)));
        // capped at max
        assert_eq!(policy.delay_for(4, 0.0), Some(Duration::from_millis(1000)));
        // exhausted attempts
        assert_eq!(policy.delay_for(5, 0.0), None);
        // jitter never exceeds max + 25%
        let jittered = policy.delay_for(4, 0.99).unwrap();
        assert!(jittered <= Duration::from_millis(1250));
        assert!(jittered >= Duration::from_millis(1000));
    }

    #[test]
    fn mock_client_is_deterministic_and_can_fail_typed() {
        let client = MockGithubClient {
            repository: Some(RepositoryInfo {
                full_name: "student/repo".to_string(),
                description: None,
                default_branch: "main".to_string(),
                private: true,
                html_url: "https://github.com/student/repo".to_string(),
                open_issues: 3,
                pushed_at: None,
            }),
            ..Default::default()
        };
        let repo = client.repository("student", "repo").unwrap();
        assert_eq!(repo.default_branch, "main");

        let failing = MockGithubClient {
            failure: Some(GithubFailureKind::PrimaryRateLimit),
            ..Default::default()
        };
        assert!(matches!(
            failing.repository("student", "repo"),
            Err(GithubError::PrimaryRateLimit { .. })
        ));
    }
}
