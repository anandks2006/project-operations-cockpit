//! GitHub REST client (read-only) with ETag caching and rate-limit awareness.
//!
//! Networking is behind [`HttpTransport`] so the client can be tested
//! deterministically without credentials or a live GitHub connection.

use crate::error::GithubError;
use crate::github::{
    classify_response, github_error, BranchInfo, ChangedFile, CheckRunInfo, CommitDetail,
    CommitInfo, GithubClient, GithubFailureKind, GithubResponseMeta, GithubUserInfo, IssueInfo,
    PullRequestDetail, PullRequestInfo, RepositoryInfo, ReviewComment, ViewerInfo,
};
use crate::secrets::Secret;
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;

pub const GITHUB_ACCEPT: &str = "application/vnd.github+json";
pub const GITHUB_RAW_ACCEPT: &str = "application/vnd.github.raw";
pub const GITHUB_API_VERSION: &str = "2022-11-28";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    /// Header names are lower-cased.
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(|value| value.as_str())
    }

    pub fn json(&self) -> Result<Value, GithubError> {
        serde_json::from_slice(&self.body).map_err(|error| GithubError::Service {
            message: format!("invalid GitHub JSON response: {error}"),
        })
    }
}

/// Minimal HTTP seam. The real implementation uses ureq (a blocking client
/// with no internal runtime, safe inside a Tokio application); tests use a
/// fake.
pub trait HttpTransport: Send + Sync {
    fn send(&self, request: HttpRequest) -> Result<HttpResponse, GithubError>;
}

pub struct UreqTransport {
    agent: ureq::Agent,
}

impl UreqTransport {
    pub fn new() -> Result<Self, GithubError> {
        Ok(Self::with_redirect_limit(5))
    }

    pub fn without_redirects() -> Self {
        Self::with_redirect_limit(0)
    }

    fn with_redirect_limit(redirects: u32) -> Self {
        let agent = ureq::AgentBuilder::new()
            .redirects(redirects)
            .timeout(std::time::Duration::from_secs(30))
            .user_agent("project-operations-cockpit")
            .build();
        Self { agent }
    }
}

impl HttpTransport for UreqTransport {
    fn send(&self, request: HttpRequest) -> Result<HttpResponse, GithubError> {
        let mut outgoing = self.agent.request(&request.method, &request.url);
        for (name, value) in &request.headers {
            outgoing = outgoing.set(name, value);
        }
        let result = if request.body.is_empty() {
            outgoing.call()
        } else {
            outgoing.send_bytes(&request.body)
        };
        let response = match result {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(error)) => {
                return Err(GithubError::Network {
                    message: error.to_string(),
                })
            }
        };
        let status = response.status();
        let mut headers = HashMap::new();
        for name in response.headers_names() {
            if let Some(value) = response.header(&name) {
                headers.insert(name.to_ascii_lowercase(), value.to_string());
            }
        }
        let mut body = Vec::new();
        response
            .into_reader()
            .read_to_end(&mut body)
            .map_err(|error| GithubError::Network {
                message: error.to_string(),
            })?;
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

/// Last observed GitHub rate-limit state. Non-urgent work can be queued until
/// `limited_until` instead of hammering the API.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RateLimitState {
    pub remaining: Option<u64>,
    pub reset_at: Option<DateTime<Utc>>,
    pub retry_after_at: Option<DateTime<Utc>>,
}

impl RateLimitState {
    pub fn limited_until(&self) -> Option<DateTime<Utc>> {
        if self.remaining == Some(0) {
            self.retry_after_at.max(self.reset_at)
        } else {
            self.retry_after_at
        }
    }

    pub fn is_limited(&self, now: DateTime<Utc>) -> bool {
        self.limited_until()
            .map(|until| until > now)
            .unwrap_or(false)
    }
}

#[derive(Clone)]
struct CacheEntry {
    etag: String,
    body: Vec<u8>,
}

pub struct HttpGithubClient<T: HttpTransport> {
    transport: T,
    token: Secret,
    base_url: String,
    cache: Mutex<HashMap<String, CacheEntry>>,
    rate_limit: Mutex<RateLimitState>,
}

impl HttpGithubClient<UreqTransport> {
    pub fn new(token: Secret) -> Result<Self, GithubError> {
        Ok(Self::with_transport(
            token,
            "https://api.github.com",
            UreqTransport::new()?,
        ))
    }
}

impl<T: HttpTransport> HttpGithubClient<T> {
    pub fn with_transport(token: Secret, base_url: impl Into<String>, transport: T) -> Self {
        Self {
            transport,
            token,
            base_url: base_url.into(),
            cache: Mutex::new(HashMap::new()),
            rate_limit: Mutex::new(RateLimitState::default()),
        }
    }

    pub fn rate_limit(&self) -> RateLimitState {
        *self.rate_limit.lock().expect("rate limit lock")
    }

    fn capture_rate_limit(&self, response: &HttpResponse) {
        let mut state = self.rate_limit.lock().expect("rate limit lock");
        if let Some(remaining) = response
            .header("x-ratelimit-remaining")
            .and_then(|value| value.parse().ok())
        {
            state.remaining = Some(remaining);
        }
        if let Some(reset) = response
            .header("x-ratelimit-reset")
            .and_then(|value| value.parse::<i64>().ok())
        {
            state.reset_at = DateTime::from_timestamp(reset, 0).map(|dt| dt.with_timezone(&Utc));
        }
        if let Some(retry_after) = response
            .header("retry-after")
            .and_then(|value| value.parse::<i64>().ok())
        {
            state.retry_after_at = Some(Utc::now() + Duration::seconds(retry_after));
        }
    }

    fn error_message(response: &HttpResponse) -> String {
        if let Ok(value) = serde_json::from_slice::<Value>(&response.body) {
            if let Some(message) = value.get("message").and_then(|message| message.as_str()) {
                return message.to_string();
            }
        }
        String::from_utf8_lossy(&response.body)
            .chars()
            .take(500)
            .collect()
    }

    fn get(&self, path: &str, accept: &str) -> Result<Vec<u8>, GithubError> {
        Ok(self.get_response(path, accept)?.body)
    }

    fn get_response(&self, path: &str, accept: &str) -> Result<HttpResponse, GithubError> {
        let url = format!("{}{}", self.base_url.trim_end_matches('/'), path);
        let cache_key = format!("{url}|{accept}");
        let cached = self
            .cache
            .lock()
            .expect("cache lock")
            .get(&cache_key)
            .cloned();

        let mut headers = vec![
            ("accept".to_string(), accept.to_string()),
            (
                "authorization".to_string(),
                format!("Bearer {}", self.token.expose()),
            ),
            (
                "x-github-api-version".to_string(),
                GITHUB_API_VERSION.to_string(),
            ),
            (
                "user-agent".to_string(),
                "project-operations-cockpit".to_string(),
            ),
        ];
        if let Some(entry) = &cached {
            headers.push(("if-none-match".to_string(), entry.etag.clone()));
        }

        let response = self.transport.send(HttpRequest {
            method: "GET".to_string(),
            url,
            headers,
            body: Vec::new(),
        })?;
        self.capture_rate_limit(&response);

        match response.status {
            200..=299 => {
                if let Some(etag) = response.header("etag") {
                    self.cache.lock().expect("cache lock").insert(
                        cache_key,
                        CacheEntry {
                            etag: etag.to_string(),
                            body: response.body.clone(),
                        },
                    );
                }
                Ok(response)
            }
            304 => {
                let entry = cached.ok_or_else(|| GithubError::Service {
                    message: "GitHub returned 304 for an uncached request".to_string(),
                })?;
                Ok(HttpResponse {
                    status: 304,
                    headers: HashMap::new(),
                    body: entry.body,
                })
            }
            status => {
                let meta = GithubResponseMeta {
                    remaining: response
                        .header("x-ratelimit-remaining")
                        .and_then(|value| value.parse().ok()),
                    retry_after_seconds: response
                        .header("retry-after")
                        .and_then(|value| value.parse().ok()),
                    reset_at: response
                        .header("x-ratelimit-reset")
                        .and_then(|value| value.parse::<i64>().ok())
                        .and_then(|epoch| DateTime::from_timestamp(epoch, 0))
                        .map(|dt| dt.with_timezone(&Utc)),
                    message: Self::error_message(&response),
                };
                let kind = classify_response(status, &meta).unwrap_or(GithubFailureKind::Other);
                Err(github_error(kind, &meta))
            }
        }
    }

    fn get_json(&self, path: &str) -> Result<Value, GithubError> {
        let body = self.get(path, GITHUB_ACCEPT)?;
        serde_json::from_slice(&body).map_err(|error| GithubError::Service {
            message: format!("invalid GitHub JSON response: {error}"),
        })
    }
}

fn malformed(field: &str) -> GithubError {
    GithubError::Service {
        message: format!("GitHub response is missing `{field}`"),
    }
}

fn string_at(value: &Value, path: &[&str]) -> Result<String, GithubError> {
    let mut current = value;
    for key in path {
        current = current.get(*key).ok_or_else(|| malformed(key))?;
    }
    current
        .as_str()
        .map(|value| value.to_string())
        .ok_or_else(|| malformed(path.last().copied().unwrap_or("value")))
}

fn number_at(value: &Value, path: &[&str]) -> Option<u64> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_u64()
}

fn time_at(value: &Value, path: &[&str]) -> Result<DateTime<Utc>, GithubError> {
    let raw = string_at(value, path)?;
    DateTime::parse_from_rfc3339(&raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|_| malformed(path.last().copied().unwrap_or("timestamp")))
}

fn time_opt(value: Option<&Value>) -> Option<DateTime<Utc>> {
    value
        .and_then(|value| value.as_str())
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn parse_repository(value: &Value) -> Result<RepositoryInfo, GithubError> {
    Ok(RepositoryInfo {
        full_name: string_at(value, &["full_name"])?,
        description: value
            .get("description")
            .and_then(|description| description.as_str())
            .map(|description| description.to_string()),
        default_branch: string_at(value, &["default_branch"])?,
        private: value
            .get("private")
            .and_then(|private| private.as_bool())
            .unwrap_or(false),
        html_url: string_at(value, &["html_url"])?,
        open_issues: number_at(value, &["open_issues_count"]).unwrap_or(0) as u32,
        pushed_at: time_opt(value.get("pushed_at")),
    })
}

pub fn parse_pull(value: &Value) -> Result<PullRequestInfo, GithubError> {
    Ok(PullRequestInfo {
        number: number_at(value, &["number"]).ok_or_else(|| malformed("number"))?,
        title: string_at(value, &["title"])?,
        body: value
            .get("body")
            .and_then(|body| body.as_str())
            .unwrap_or_default()
            .to_string(),
        state: string_at(value, &["state"])?,
        draft: value
            .get("draft")
            .and_then(|draft| draft.as_bool())
            .unwrap_or(false),
        author: string_at(value, &["user", "login"])?,
        head_branch: string_at(value, &["head", "ref"])?,
        base_branch: string_at(value, &["base", "ref"])?,
        updated_at: time_at(value, &["updated_at"])?,
        html_url: string_at(value, &["html_url"])?,
    })
}

pub fn parse_branch(value: &Value) -> Result<BranchInfo, GithubError> {
    Ok(BranchInfo {
        name: string_at(value, &["name"])?,
        commit_sha: string_at(value, &["commit", "sha"])?,
        protected: value
            .get("protected")
            .and_then(|protected| protected.as_bool())
            .unwrap_or(false),
    })
}

pub fn parse_issue(value: &Value) -> Result<IssueInfo, GithubError> {
    let labels = value
        .get("labels")
        .and_then(|labels| labels.as_array())
        .map(|labels| {
            labels
                .iter()
                .filter_map(|label| label.get("name").and_then(|name| name.as_str()))
                .map(|name| name.to_string())
                .collect()
        })
        .unwrap_or_default();
    Ok(IssueInfo {
        number: number_at(value, &["number"]).ok_or_else(|| malformed("number"))?,
        title: string_at(value, &["title"])?,
        state: string_at(value, &["state"])?,
        author: string_at(value, &["user", "login"])?,
        labels,
        updated_at: time_at(value, &["updated_at"])?,
    })
}

pub fn parse_commit(value: &Value) -> Result<CommitInfo, GithubError> {
    Ok(CommitInfo {
        sha: string_at(value, &["sha"])?,
        message: string_at(value, &["commit", "message"])?,
        author: string_at(value, &["commit", "author", "name"])?,
        authored_at: time_at(value, &["commit", "author", "date"])?,
    })
}

pub fn parse_check_run(value: &Value) -> Result<CheckRunInfo, GithubError> {
    Ok(CheckRunInfo {
        name: string_at(value, &["name"])?,
        status: string_at(value, &["status"])?,
        conclusion: value
            .get("conclusion")
            .and_then(|conclusion| conclusion.as_str())
            .map(|conclusion| conclusion.to_string()),
    })
}

fn encode_segment(value: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_~.".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

impl<T: HttpTransport> GithubClient for HttpGithubClient<T> {
    fn repository(&self, owner: &str, name: &str) -> Result<RepositoryInfo, GithubError> {
        parse_repository(&self.get_json(&format!("/repos/{owner}/{name}"))?)
    }

    fn branches(&self, owner: &str, name: &str) -> Result<Vec<BranchInfo>, GithubError> {
        let value = self.get_json(&format!("/repos/{owner}/{name}/branches?per_page=100"))?;
        let array = value.as_array().ok_or_else(|| malformed("branches"))?;
        array.iter().map(parse_branch).collect()
    }

    fn pull_requests(&self, owner: &str, name: &str) -> Result<Vec<PullRequestInfo>, GithubError> {
        let value = self.get_json(&format!(
            "/repos/{owner}/{name}/pulls?state=open&per_page=100"
        ))?;
        let array = value.as_array().ok_or_else(|| malformed("pull requests"))?;
        array.iter().map(parse_pull).collect()
    }

    fn pull_request(
        &self,
        owner: &str,
        name: &str,
        number: u64,
    ) -> Result<PullRequestDetail, GithubError> {
        let pull_value = self.get_json(&format!("/repos/{owner}/{name}/pulls/{number}"))?;
        let pull = parse_pull(&pull_value)?;
        let files_value = self.get_json(&format!(
            "/repos/{owner}/{name}/pulls/{number}/files?per_page=100"
        ))?;
        let files = files_value.as_array().ok_or_else(|| malformed("files"))?;
        let changed_files = files
            .iter()
            .map(|file| {
                Ok(ChangedFile {
                    filename: string_at(file, &["filename"])?,
                    status: string_at(file, &["status"])?,
                    additions: number_at(file, &["additions"]).unwrap_or(0),
                    deletions: number_at(file, &["deletions"]).unwrap_or(0),
                    patch: file
                        .get("patch")
                        .and_then(|patch| patch.as_str())
                        .map(|patch| patch.to_string()),
                })
            })
            .collect::<Result<Vec<_>, GithubError>>()?;
        Ok(PullRequestDetail {
            pull,
            body: pull_value
                .get("body")
                .and_then(|body| body.as_str())
                .unwrap_or_default()
                .to_string(),
            additions: number_at(&pull_value, &["additions"]).unwrap_or(0),
            deletions: number_at(&pull_value, &["deletions"]).unwrap_or(0),
            changed_files,
        })
    }

    fn pull_request_comments(
        &self,
        owner: &str,
        name: &str,
        number: u64,
    ) -> Result<Vec<ReviewComment>, GithubError> {
        let inline = self.get_json(&format!(
            "/repos/{owner}/{name}/pulls/{number}/comments?per_page=100"
        ))?;
        let conversation = self.get_json(&format!(
            "/repos/{owner}/{name}/issues/{number}/comments?per_page=100"
        ))?;
        let mut comments = Vec::new();
        for item in inline
            .as_array()
            .ok_or_else(|| malformed("pull request comments"))?
        {
            comments.push(ReviewComment {
                id: number_at(item, &["id"]).ok_or_else(|| malformed("id"))?,
                author: string_at(item, &["user", "login"])?,
                body: item
                    .get("body")
                    .and_then(|body| body.as_str())
                    .unwrap_or_default()
                    .to_string(),
                path: item
                    .get("path")
                    .and_then(|path| path.as_str())
                    .map(|path| path.to_string()),
                created_at: time_at(item, &["created_at"])?,
                html_url: string_at(item, &["html_url"])?,
            });
        }
        for item in conversation
            .as_array()
            .ok_or_else(|| malformed("issue comments"))?
        {
            comments.push(ReviewComment {
                id: number_at(item, &["id"]).ok_or_else(|| malformed("id"))?,
                author: string_at(item, &["user", "login"])?,
                body: item
                    .get("body")
                    .and_then(|body| body.as_str())
                    .unwrap_or_default()
                    .to_string(),
                path: None,
                created_at: time_at(item, &["created_at"])?,
                html_url: string_at(item, &["html_url"])?,
            });
        }
        comments.sort_by_key(|comment| comment.created_at);
        Ok(comments)
    }

    fn commit(&self, owner: &str, name: &str, sha: &str) -> Result<CommitDetail, GithubError> {
        let value = self.get_json(&format!("/repos/{owner}/{name}/commits/{sha}"))?;
        let commit = parse_commit(&value)?;
        let files = value
            .get("files")
            .and_then(|files| files.as_array())
            .map(|files| {
                files
                    .iter()
                    .map(|file| {
                        Ok(ChangedFile {
                            filename: string_at(file, &["filename"])?,
                            status: string_at(file, &["status"])?,
                            additions: number_at(file, &["additions"]).unwrap_or(0),
                            deletions: number_at(file, &["deletions"]).unwrap_or(0),
                            patch: file
                                .get("patch")
                                .and_then(|patch| patch.as_str())
                                .map(|patch| patch.to_string()),
                        })
                    })
                    .collect::<Result<Vec<_>, GithubError>>()
            })
            .transpose()?
            .unwrap_or_default();
        Ok(CommitDetail {
            commit,
            files,
            additions: number_at(&value, &["stats", "additions"]).unwrap_or(0),
            deletions: number_at(&value, &["stats", "deletions"]).unwrap_or(0),
        })
    }

    fn issues(&self, owner: &str, name: &str) -> Result<Vec<IssueInfo>, GithubError> {
        let value = self.get_json(&format!(
            "/repos/{owner}/{name}/issues?state=open&per_page=100"
        ))?;
        let array = value.as_array().ok_or_else(|| malformed("issues"))?;
        array
            .iter()
            // The issues endpoint also returns pull requests.
            .filter(|issue| issue.get("pull_request").is_none())
            .map(parse_issue)
            .collect()
    }

    fn commits(
        &self,
        owner: &str,
        name: &str,
        limit: usize,
    ) -> Result<Vec<CommitInfo>, GithubError> {
        let value = self.get_json(&format!(
            "/repos/{owner}/{name}/commits?per_page={}",
            limit.clamp(1, 100)
        ))?;
        let array = value.as_array().ok_or_else(|| malformed("commits"))?;
        array.iter().map(parse_commit).collect()
    }

    fn check_runs(&self, owner: &str, name: &str) -> Result<Vec<CheckRunInfo>, GithubError> {
        let repository = parse_repository(&self.get_json(&format!("/repos/{owner}/{name}"))?)?;
        let value = self.get_json(&format!(
            "/repos/{owner}/{name}/commits/{}/check-runs?per_page=100",
            encode_segment(&repository.default_branch)
        ))?;
        let array = value
            .get("check_runs")
            .and_then(|runs| runs.as_array())
            .ok_or_else(|| malformed("check_runs"))?;
        array.iter().map(parse_check_run).collect()
    }

    fn readme(&self, owner: &str, name: &str) -> Result<Option<String>, GithubError> {
        match self.get(&format!("/repos/{owner}/{name}/readme"), GITHUB_RAW_ACCEPT) {
            Ok(body) => Ok(Some(String::from_utf8_lossy(&body).to_string())),
            Err(GithubError::NotFound { .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn viewer(&self) -> Result<ViewerInfo, GithubError> {
        let response = self.get_response("/user", GITHUB_ACCEPT)?;
        let value = response.json()?;
        Ok(ViewerInfo {
            login: string_at(&value, &["login"])?,
            name: value
                .get("name")
                .and_then(|name| name.as_str())
                .map(|name| name.to_string()),
            scopes: response
                .header("x-oauth-scopes")
                .unwrap_or_default()
                .split(',')
                .map(|scope| scope.trim())
                .filter(|scope| !scope.is_empty())
                .map(|scope| scope.to_string())
                .collect(),
            id: number_at(&value, &["id"]).ok_or_else(|| malformed("id"))?,
            html_url: string_at(&value, &["html_url"])?,
        })
    }

    fn user(&self, username: &str) -> Result<GithubUserInfo, GithubError> {
        let value = self.get_json(&format!("/users/{username}"))?;
        parse_user(&value)
    }
}

pub fn parse_user(value: &Value) -> Result<GithubUserInfo, GithubError> {
    Ok(GithubUserInfo {
        login: string_at(value, &["login"])?,
        id: number_at(value, &["id"]).ok_or_else(|| malformed("id"))?,
        html_url: string_at(value, &["html_url"])?,
        name: value
            .get("name")
            .and_then(|name| name.as_str())
            .map(|name| name.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct FakeTransport {
        responses: Mutex<VecDeque<HttpResponse>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl FakeTransport {
        fn with(responses: Vec<HttpResponse>) -> Self {
            Self {
                responses: Mutex::new(responses.into_iter().collect()),
                requests: Mutex::new(Vec::new()),
            }
        }

        fn requests(&self) -> Vec<HttpRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl HttpTransport for FakeTransport {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, GithubError> {
            self.requests.lock().unwrap().push(request);
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| GithubError::Service {
                    message: "no fake response queued".to_string(),
                })
        }
    }

    fn response(status: u16, headers: &[(&str, &str)], body: Value) -> HttpResponse {
        HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| (name.to_ascii_lowercase(), value.to_string()))
                .collect(),
            body: serde_json::to_vec(&body).unwrap(),
        }
    }

    fn raw_response(status: u16, headers: &[(&str, &str)], body: &str) -> HttpResponse {
        HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| (name.to_ascii_lowercase(), value.to_string()))
                .collect(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn repository_json() -> Value {
        json!({
            "full_name": "acme/demo",
            "description": "A demo repository",
            "default_branch": "main",
            "private": true,
            "html_url": "https://github.com/acme/demo",
            "open_issues_count": 4,
            "pushed_at": "2026-01-02T03:04:05Z"
        })
    }

    #[test]
    fn requests_are_authenticated_and_versioned() {
        let transport = FakeTransport::with(vec![response(200, &[], repository_json())]);
        let client = HttpGithubClient::with_transport(
            Secret::new("ghp_test_token"),
            "https://api.example.test/",
            transport,
        );
        let repo = client.repository("acme", "demo").unwrap();
        assert_eq!(repo.full_name, "acme/demo");
        assert_eq!(repo.default_branch, "main");
        assert!(repo.private);

        let requests = client.transport.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].url, "https://api.example.test/repos/acme/demo");
        assert_eq!(requests[0].method, "GET");
        let headers: HashMap<_, _> = requests[0].headers.iter().cloned().collect();
        assert_eq!(headers["authorization"], "Bearer ghp_test_token");
        assert_eq!(headers["x-github-api-version"], GITHUB_API_VERSION);
    }

    #[test]
    fn etag_cache_prevents_refetching_unchanged_data() {
        let transport = FakeTransport::with(vec![
            response(200, &[("etag", "W/\"abc\"")], repository_json()),
            HttpResponse {
                status: 304,
                headers: HashMap::new(),
                body: Vec::new(),
            },
        ]);
        let client = HttpGithubClient::with_transport(
            Secret::new("token"),
            "https://api.example.test",
            transport,
        );
        let first = client.repository("acme", "demo").unwrap();
        let second = client.repository("acme", "demo").unwrap();
        assert_eq!(first, second);

        let requests = client.transport.requests();
        assert_eq!(requests.len(), 2);
        let headers: HashMap<_, _> = requests[1].headers.iter().cloned().collect();
        assert_eq!(headers["if-none-match"], "W/\"abc\"");
    }

    #[test]
    fn rate_limit_headers_update_state_and_are_typed() {
        let transport = FakeTransport::with(vec![response(
            403,
            &[
                ("x-ratelimit-remaining", "0"),
                ("x-ratelimit-reset", "4102444800"),
            ],
            json!({ "message": "API rate limit exceeded" }),
        )]);
        let client = HttpGithubClient::with_transport(
            Secret::new("token"),
            "https://api.example.test",
            transport,
        );
        let error = client.repository("acme", "demo").unwrap_err();
        assert!(matches!(error, GithubError::PrimaryRateLimit { .. }));
        let state = client.rate_limit();
        assert_eq!(state.remaining, Some(0));
        assert!(state.is_limited(Utc::now()));
    }

    #[test]
    fn secondary_limit_uses_retry_after() {
        let transport = FakeTransport::with(vec![response(
            403,
            &[("retry-after", "30")],
            json!({ "message": "You have exceeded a secondary rate limit" }),
        )]);
        let client = HttpGithubClient::with_transport(
            Secret::new("token"),
            "https://api.example.test",
            transport,
        );
        let error = client.pull_requests("acme", "demo").unwrap_err();
        assert!(matches!(error, GithubError::SecondaryRateLimit { .. }));
        assert!(client.rate_limit().is_limited(Utc::now()));
    }

    #[test]
    fn authentication_and_missing_repositories_are_distinct() {
        let transport = FakeTransport::with(vec![
            response(401, &[], json!({ "message": "Bad credentials" })),
            response(404, &[], json!({ "message": "Not Found" })),
        ]);
        let client = HttpGithubClient::with_transport(
            Secret::new("token"),
            "https://api.example.test",
            transport,
        );
        assert!(matches!(
            client.repository("acme", "demo"),
            Err(GithubError::Authentication { .. })
        ));
        assert!(matches!(
            client.repository("acme", "demo"),
            Err(GithubError::NotFound { .. })
        ));
    }

    #[test]
    fn pull_request_detail_combines_endpoints_and_parses_files() {
        let transport = FakeTransport::with(vec![
            response(
                200,
                &[],
                json!({
                    "number": 12,
                    "title": "Fix auth",
                    "state": "open",
                    "draft": false,
                    "user": { "login": "student-024" },
                    "head": { "ref": "fix-auth" },
                    "base": { "ref": "main" },
                    "updated_at": "2026-02-03T04:05:06Z",
                    "html_url": "https://github.com/acme/demo/pull/12",
                    "body": "Closes AUTH-001",
                    "additions": 10,
                    "deletions": 2
                }),
            ),
            response(
                200,
                &[],
                json!([{
                    "filename": "src/auth.rs",
                    "status": "modified",
                    "additions": 10,
                    "deletions": 2,
                    "patch": "@@ -1 +1 @@\n-old\n+new"
                }]),
            ),
        ]);
        let client = HttpGithubClient::with_transport(
            Secret::new("token"),
            "https://api.example.test",
            transport,
        );
        let detail = client.pull_request("acme", "demo", 12).unwrap();
        assert_eq!(detail.pull.number, 12);
        assert_eq!(detail.body, "Closes AUTH-001");
        assert_eq!(detail.changed_files.len(), 1);
        assert_eq!(detail.changed_files[0].filename, "src/auth.rs");
        assert!(detail.changed_files[0]
            .patch
            .as_deref()
            .unwrap()
            .contains("+new"));
    }

    #[test]
    fn readme_uses_raw_representation_and_missing_is_none() {
        let transport = FakeTransport::with(vec![
            raw_response(200, &[], "# Demo\n"),
            raw_response(404, &[], "{}"),
        ]);
        let client = HttpGithubClient::with_transport(
            Secret::new("token"),
            "https://api.example.test",
            transport,
        );
        assert_eq!(
            client.readme("acme", "demo").unwrap().as_deref(),
            Some("# Demo\n")
        );
        assert_eq!(client.readme("acme", "demo").unwrap(), None);
        let requests = client.transport.requests();
        let headers: HashMap<_, _> = requests[0].headers.iter().cloned().collect();
        assert_eq!(headers["accept"], GITHUB_RAW_ACCEPT);
    }

    #[test]
    fn issues_endpoint_excludes_pull_requests() {
        let transport = FakeTransport::with(vec![response(
            200,
            &[],
            json!([
                {
                    "number": 3, "title": "Issue", "state": "open",
                    "user": { "login": "student" }, "labels": [{ "name": "bug" }],
                    "updated_at": "2026-01-01T00:00:00Z"
                },
                {
                    "number": 4, "title": "PR masquerading as issue", "state": "open",
                    "user": { "login": "student" }, "labels": [],
                    "updated_at": "2026-01-01T00:00:00Z",
                    "pull_request": { "url": "https://api.github.com/pulls/4" }
                }
            ]),
        )]);
        let client = HttpGithubClient::with_transport(
            Secret::new("token"),
            "https://api.example.test",
            transport,
        );
        let issues = client.issues("acme", "demo").unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].labels, vec!["bug"]);
    }

    #[test]
    fn pull_request_comments_merge_inline_and_conversation() {
        let transport = FakeTransport::with(vec![
            response(
                200,
                &[],
                json!([{
                    "id": 2,
                    "user": { "login": "reviewer" },
                    "body": "inline note",
                    "path": "src/auth.rs",
                    "created_at": "2026-01-02T00:00:00Z",
                    "html_url": "https://github.com/acme/demo/pull/7#discussion_r2"
                }]),
            ),
            response(
                200,
                &[],
                json!([{
                    "id": 1,
                    "user": { "login": "author" },
                    "body": "reply",
                    "created_at": "2026-01-01T00:00:00Z",
                    "html_url": "https://github.com/acme/demo/pull/7#issuecomment-1"
                }]),
            ),
        ]);
        let client = HttpGithubClient::with_transport(
            Secret::new("token"),
            "https://api.example.test",
            transport,
        );
        let comments = client.pull_request_comments("acme", "demo", 7).unwrap();
        assert_eq!(comments.len(), 2);
        assert_eq!(comments[0].id, 1);
        assert_eq!(comments[1].path.as_deref(), Some("src/auth.rs"));
    }

    #[test]
    fn commit_detail_parses_files_and_stats() {
        let transport = FakeTransport::with(vec![response(
            200,
            &[],
            json!({
                "sha": "abc123",
                "commit": {
                    "message": "Fix auth",
                    "author": { "name": "Student", "date": "2026-01-01T00:00:00Z" }
                },
                "stats": { "additions": 12, "deletions": 3 },
                "files": [{
                    "filename": "src/auth.rs",
                    "status": "modified",
                    "additions": 12,
                    "deletions": 3,
                    "patch": "@@ -1 +1 @@"
                }]
            }),
        )]);
        let client = HttpGithubClient::with_transport(
            Secret::new("token"),
            "https://api.example.test",
            transport,
        );
        let detail = client.commit("acme", "demo", "abc123").unwrap();
        assert_eq!(detail.commit.sha, "abc123");
        assert_eq!(detail.additions, 12);
        assert_eq!(detail.deletions, 3);
        assert_eq!(detail.files.len(), 1);
        assert_eq!(detail.files[0].patch.as_deref(), Some("@@ -1 +1 @@"));
    }

    #[test]
    fn viewer_reports_login_and_oauth_scopes() {
        let transport = FakeTransport::with(vec![response(
            200,
            &[("x-oauth-scopes", "repo, read:user")],
            json!({
                "login": "octocat",
                "name": "The Octocat",
                "id": 583231,
                "html_url": "https://github.com/octocat"
            }),
        )]);
        let client = HttpGithubClient::with_transport(
            Secret::new("token"),
            "https://api.example.test",
            transport,
        );
        let viewer = client.viewer().unwrap();
        assert_eq!(viewer.login, "octocat");
        assert_eq!(viewer.name.as_deref(), Some("The Octocat"));
        assert_eq!(viewer.id, 583231);
        assert_eq!(viewer.scopes, vec!["repo", "read:user"]);
    }

    #[test]
    fn user_lookup_parses_the_immutable_account_id() {
        let transport = FakeTransport::with(vec![response(
            200,
            &[],
            json!({
                "login": "student-024",
                "id": 424242,
                "html_url": "https://github.com/student-024",
                "name": "Student Twenty Four"
            }),
        )]);
        let client = HttpGithubClient::with_transport(
            Secret::new("token"),
            "https://api.example.test",
            transport,
        );
        let user = client.user("student-024").unwrap();
        assert_eq!(user.login, "student-024");
        assert_eq!(user.id, 424242);
        assert_eq!(user.html_url, "https://github.com/student-024");
    }
}
