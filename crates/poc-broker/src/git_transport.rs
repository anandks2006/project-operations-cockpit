//! Git smart HTTP forwarding for repository-scoped broker leases.

use super::{BrokerError, BrokerState, CredentialLease, GitGrant, BROKER_CREDENTIAL_SERVICE};
use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::Utc;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

pub(super) fn repository_parts(repository: &str) -> Result<(&str, &str), BrokerError> {
    let invalid = || BrokerError::BadRequest("expected a GitHub owner/repository".into());
    let (owner, name) = repository.split_once('/').ok_or_else(invalid)?;
    if owner.is_empty()
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || matches!(name, "" | "." | "..")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err(invalid());
    }
    Ok((owner, name))
}

#[derive(Clone, Copy)]
enum Service {
    Upload,
    Receive,
}

impl Service {
    fn parse(method: &Method, operation: &str, query: Option<&str>) -> Result<Self, BrokerError> {
        match (method, operation, query) {
            (&Method::GET, "info/refs", Some("service=git-upload-pack"))
            | (&Method::POST, "git-upload-pack", None) => Ok(Self::Upload),
            (&Method::GET, "info/refs", Some("service=git-receive-pack"))
            | (&Method::POST, "git-receive-pack", None) => Ok(Self::Receive),
            _ => Err(BrokerError::BadRequest("unsupported Git operation".into())),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Upload => "git-upload-pack",
            Self::Receive => "git-receive-pack",
        }
    }
}

fn lease_from_headers(
    state: &BrokerState,
    headers: &HeaderMap,
) -> Result<CredentialLease, BrokerError> {
    let unauthorized = || BrokerError::Unauthorized("valid broker Git lease required".into());
    let encoded = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Basic "))
        .ok_or_else(unauthorized)?;
    let decoded = STANDARD.decode(encoded).map_err(|_| unauthorized())?;
    let lease_id = std::str::from_utf8(&decoded)
        .ok()
        .and_then(|credential| credential.strip_prefix("rivet:"))
        .ok_or_else(unauthorized)?;
    validate_lease(state, lease_id)
}

fn validate_lease(state: &BrokerState, lease_id: &str) -> Result<CredentialLease, BrokerError> {
    let unauthorized = || BrokerError::Unauthorized("valid broker lease required".into());
    let lease = state
        .leases
        .lock()
        .map_err(|_| BrokerError::Unavailable("lease lock".into()))?
        .get(lease_id)
        .filter(|lease| lease.expires_at > Utc::now())
        .cloned()
        .ok_or_else(unauthorized)?;
    if state
        .broker
        .authenticate_hash(&lease.operator_token_hash)?
        .as_deref()
        != Some(lease.operator_id.as_str())
    {
        return Err(unauthorized());
    }
    Ok(lease)
}

#[derive(Deserialize)]
struct RepositoryIdentity {
    id: u64,
    full_name: String,
    owner: RepositoryOwner,
}

#[derive(Deserialize)]
struct RepositoryOwner {
    id: u64,
}

pub(super) async fn proxy(
    State(state): State<Arc<BrokerState>>,
    Path((owner, repository, operation)): Path<(String, String, String)>,
    request: Request,
) -> Result<Response, BrokerError> {
    let Some(name) = repository.strip_suffix(".git") else {
        return Err(BrokerError::BadRequest(
            "expected a .git repository path".into(),
        ));
    };
    let full_name = format!("{owner}/{name}");
    repository_parts(&full_name)?;
    let service = Service::parse(request.method(), &operation, request.uri().query())?;
    let lease = match lease_from_headers(&state, request.headers()) {
        Ok(lease) => lease,
        Err(error @ BrokerError::Unauthorized(_)) => {
            let mut response = error.into_response();
            response.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                header::HeaderValue::from_static("Basic realm=\"Rivet Git\""),
            );
            return Ok(response);
        }
        Err(error) => return Err(error),
    };

    let audit = |outcome, detail| {
        state.broker.audit(
            Some(&lease.operator_id),
            Some(&lease.student_id),
            Some(&lease.project_id),
            Some(&lease.repository),
            service.name(),
            outcome,
            detail,
        )
    };
    let result = forward(
        &state,
        &lease,
        &full_name,
        &operation,
        service,
        request,
        ("https://api.github.com", "https://github.com"),
    )
    .await;
    match &result {
        Ok(response) if response.status().is_success() => audit("ok", "GitHub accepted request")?,
        Ok(_) => audit("failed", "GitHub rejected request")?,
        Err(BrokerError::Forbidden(_)) => {
            audit("denied", "Git request outside current authorization")?
        }
        Err(_) => audit("failed", "Git request could not be completed")?,
    }
    result
}

async fn verified_repository(
    state: &BrokerState,
    lease: &CredentialLease,
    repository: &str,
    write: bool,
    api_base: &str,
) -> Result<
    (
        reqwest::Client,
        poc_adapters::secrets::Secret,
        serde_json::Value,
    ),
    BrokerError,
> {
    if lease.repository != repository || (write && !lease.write) {
        return Err(BrokerError::Forbidden(
            "Git lease does not cover this request".into(),
        ));
    }
    let student = state
        .broker
        .student(&lease.student_id)?
        .filter(|student| {
            student.authorization_status == "authorized"
                && student.github_account_id == lease.student_account_id
        })
        .ok_or_else(|| BrokerError::Forbidden("student authorization was revoked".into()))?;
    if !state.broker.has_git_grant(&GitGrant {
        operator_id: &lease.operator_id,
        project_id: &lease.project_id,
        student_id: &lease.student_id,
        repository,
        repository_id: &lease.repository_id,
        owner_account_id: &lease.owner_account_id,
        write,
    })? {
        return Err(BrokerError::Forbidden(
            "repository grant was revoked".into(),
        ));
    }
    let reference = student
        .credential_ref
        .ok_or_else(|| BrokerError::Forbidden("student credential is unavailable".into()))?;
    let credential = state
        .credentials
        .get(BROKER_CREDENTIAL_SERVICE, &reference)
        .map_err(|_| BrokerError::Unavailable("student credential store is unavailable".into()))?
        .ok_or_else(|| BrokerError::Forbidden("student credential is unavailable".into()))?;

    let unavailable = |_| BrokerError::Unavailable("GitHub transport failed".into());
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(180))
        .build()
        .map_err(unavailable)?;
    let metadata = client
        .get(format!("{api_base}/repos/{repository}"))
        .header(header::USER_AGENT, "RivetBroker")
        .bearer_auth(credential.expose())
        .send()
        .await
        .map_err(unavailable)?;
    match metadata.status() {
        StatusCode::OK => {}
        StatusCode::FORBIDDEN | StatusCode::NOT_FOUND | StatusCode::UNAUTHORIZED => {
            return Err(BrokerError::Forbidden(
                "GitHub did not confirm repository access".into(),
            ));
        }
        _ => {
            return Err(BrokerError::Unavailable(
                "GitHub repository verification failed".into(),
            ))
        }
    }
    let value: serde_json::Value = metadata.json().await.map_err(unavailable)?;
    let identity: RepositoryIdentity = serde_json::from_value(value.clone()).map_err(|_| {
        BrokerError::Unavailable("GitHub returned invalid repository metadata".into())
    })?;
    if !identity.full_name.eq_ignore_ascii_case(repository)
        || identity.id.to_string() != lease.repository_id
        || identity.owner.id.to_string() != lease.owner_account_id
    {
        return Err(BrokerError::Forbidden(
            "GitHub repository identity changed".into(),
        ));
    }

    Ok((client, credential, value))
}

fn metadata_upstream_path(path: &str) -> Option<String> {
    if let Some(reference) = path
        .strip_prefix("commits/")
        .and_then(|tail| tail.strip_suffix("/check-runs"))
    {
        if reference.split('/').all(safe_ref_component) {
            return Some(format!(
                "commits/{}/check-runs",
                reference.replace('/', "%2F")
            ));
        }
        return None;
    }
    let parts: Vec<_> = path.split('/').collect();
    let number = |value: &str| value.parse::<u64>().is_ok();
    let allowed = match parts.as_slice() {
        ["branches" | "pulls" | "issues" | "commits" | "readme"] => true,
        ["pulls", id] | ["pulls", id, "files" | "comments"] | ["issues", id, "comments"] => {
            number(id)
        }
        ["commits", reference] => safe_ref_component(reference),
        _ => false,
    };
    allowed.then(|| path.to_owned())
}

fn safe_ref_component(value: &str) -> bool {
    !matches!(value, "" | "." | "..")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

pub(super) async fn metadata_root(
    State(state): State<Arc<BrokerState>>,
    Path((owner, repo)): Path<(String, String)>,
    request: Request,
) -> Result<Response, BrokerError> {
    metadata(&state, &format!("{owner}/{repo}"), None, request).await
}

pub(super) async fn metadata_detail(
    State(state): State<Arc<BrokerState>>,
    Path((owner, repo, path)): Path<(String, String, String)>,
    request: Request,
) -> Result<Response, BrokerError> {
    let path = metadata_upstream_path(&path)
        .ok_or_else(|| BrokerError::BadRequest("unsupported repository API operation".into()))?;
    metadata(&state, &format!("{owner}/{repo}"), Some(&path), request).await
}

async fn metadata(
    state: &BrokerState,
    repository: &str,
    path: Option<&str>,
    request: Request,
) -> Result<Response, BrokerError> {
    repository_parts(repository)?;
    let (parts, _) = request.into_parts();
    let lease = parts
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.strip_prefix("Bearer "))
        .ok_or_else(|| BrokerError::Unauthorized("broker read lease required".into()))?;
    let lease = validate_lease(state, lease)?;
    let result = async {
        let api = "https://api.github.com";
        let (client, credential, repository_info) =
            verified_repository(state, &lease, repository, false, api).await?;
        let Some(path) = path else {
            return Ok(axum::Json(repository_info).into_response());
        };
        let mut url = format!("{api}/repos/{repository}/{path}");
        if let Some(query) = parts.uri.query() {
            url.push('?');
            url.push_str(query);
        }
        let accept = if path == "readme" {
            "application/vnd.github.raw"
        } else {
            "application/vnd.github+json"
        };
        let upstream = client
            .get(url)
            .header(header::USER_AGENT, "RivetBroker")
            .header(header::ACCEPT, accept)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .bearer_auth(credential.expose())
            .send()
            .await
            .map_err(|_| BrokerError::Unavailable("GitHub API request failed".into()))?;
        let status = upstream.status();
        if status.is_redirection() {
            return Err(BrokerError::Forbidden("GitHub API redirected".into()));
        }
        let headers = upstream.headers().clone();
        let mut response = if status.is_success() {
            (status, Body::from_stream(upstream.bytes_stream())).into_response()
        } else {
            (
                status,
                axum::Json(serde_json::json!({"message": "GitHub rejected repository read"})),
            )
                .into_response()
        };
        for name in [
            "content-type",
            "x-ratelimit-limit",
            "x-ratelimit-remaining",
            "x-ratelimit-reset",
            "retry-after",
        ] {
            if let Some(value) = headers.get(name) {
                response.headers_mut().insert(name, value.clone());
            }
        }
        Ok(response)
    }
    .await;
    state.broker.audit(
        Some(&lease.operator_id),
        Some(&lease.student_id),
        Some(&lease.project_id),
        Some(&lease.repository),
        "github_repository_read",
        if result
            .as_ref()
            .is_ok_and(|response| response.status().is_success())
        {
            "ok"
        } else {
            "failed"
        },
        path.unwrap_or("repository"),
    )?;
    result
}

async fn forward(
    state: &BrokerState,
    lease: &CredentialLease,
    repository: &str,
    operation: &str,
    service: Service,
    request: Request,
    (api_base, git_base): (&str, &str),
) -> Result<Response, BrokerError> {
    let (client, credential, _) = verified_repository(
        state,
        lease,
        repository,
        matches!(service, Service::Receive),
        api_base,
    )
    .await?;
    let unavailable = |_| BrokerError::Unavailable("GitHub transport failed".into());

    let (parts, body) = request.into_parts();
    let mut url = format!("{git_base}/{repository}.git/{operation}");
    if let Some(query) = parts.uri.query() {
        url.push('?');
        url.push_str(query);
    }
    let mut upstream = client
        .request(parts.method.clone(), url)
        .basic_auth("x-access-token", Some(credential.expose()));
    for name in ["git-protocol", "content-type", "accept"] {
        if let Some(value) = parts.headers.get(name) {
            upstream = upstream.header(name, value);
        }
    }
    if parts.method == Method::POST {
        upstream = upstream.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }
    let upstream = upstream.send().await.map_err(unavailable)?;
    let status = upstream.status();
    if !status.is_success() {
        if status.is_redirection() {
            return Err(BrokerError::Forbidden(
                "GitHub repository redirected".into(),
            ));
        }
        return Ok((status, "GitHub rejected Git request").into_response());
    }
    let content_type = upstream.headers().get(header::CONTENT_TYPE).cloned();
    let mut response = (status, Body::from_stream(upstream.bytes_stream())).into_response();
    if let Some(content_type) = content_type {
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, content_type);
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, Json, Router};
    use poc_adapters::secrets::{CredentialStore, Secret};
    use serde_json::json;

    #[tokio::test]
    async fn proxy_uses_student_token_only_upstream_and_rechecks_scope() {
        let (state, credentials) = crate::tests::state(crate::tests::MockDevice::new(vec![]));
        let operator_token = state.broker.create_operator_token("operator-a").unwrap();
        state
            .broker
            .bind_authenticated_account("stu-1", "17", "learner")
            .unwrap();
        state
            .broker
            .set_authorized("stu-1", "repo", "fixture")
            .unwrap();
        credentials
            .set(
                BROKER_CREDENTIAL_SERVICE,
                "fixture",
                &Secret::new("upstream-fixture"),
            )
            .unwrap();
        let grant = GitGrant {
            operator_id: "operator-a",
            project_id: "proj-1",
            student_id: "stu-1",
            repository: "learner/repo",
            repository_id: "23",
            owner_account_id: "17",
            write: false,
        };
        state.broker.grant_git_access(&grant, "admin").unwrap();

        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {operator_token}").parse().unwrap(),
        );
        let response = crate::create_git_lease(
            State(state.clone()),
            Path("stu-1".to_string()),
            headers.clone(),
            Json(crate::LeaseRequest {
                project_id: "proj-1".into(),
                repository: "learner/repo".into(),
                repository_id: "23".into(),
                owner_account_id: "17".into(),
                write: false,
            }),
        )
        .await
        .unwrap();
        assert!(!response.0.to_string().contains("upstream-fixture"));
        let lease_id = response.0["lease_id"].as_str().unwrap();
        let mut git_headers = HeaderMap::new();
        git_headers.insert(
            header::AUTHORIZATION,
            format!("Basic {}", STANDARD.encode(format!("rivet:{lease_id}")))
                .parse()
                .unwrap(),
        );
        let lease = lease_from_headers(&state, &git_headers).unwrap();
        assert!(!state
            .broker
            .has_git_grant(&GitGrant {
                project_id: "proj-2",
                ..grant
            })
            .unwrap());
        assert!(!state
            .broker
            .has_git_grant(&GitGrant {
                write: true,
                ..grant
            })
            .unwrap());

        let bearer = "Bearer upstream-fixture";
        let basic = format!(
            "Basic {}",
            STANDARD.encode("x-access-token:upstream-fixture")
        );
        let fake = Router::new()
            .route(
                "/repos/learner/repo",
                get(move |headers: HeaderMap| async move {
                    assert_eq!(headers[header::AUTHORIZATION], bearer);
                    Json(json!({"id": 23, "full_name": "learner/repo", "owner": {"id": 17}}))
                }),
            )
            .route(
                "/learner/repo.git/info/refs",
                get(move |headers: HeaderMap| async move {
                    assert_eq!(headers[header::AUTHORIZATION], basic.as_str());
                    (
                        [(
                            header::CONTENT_TYPE,
                            "application/x-git-upload-pack-advertisement",
                        )],
                        "fixture-refs",
                    )
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
        let request = || {
            Request::builder()
                .uri("/info/refs?service=git-upload-pack")
                .body(Body::empty())
                .unwrap()
        };
        let upstream = (&base[..], &base[..]);

        let result = forward(
            &state,
            &lease,
            "learner/repo",
            "info/refs",
            Service::Upload,
            request(),
            upstream,
        )
        .await
        .unwrap();
        assert_eq!(result.status(), StatusCode::OK);
        assert_eq!(
            result.headers()[header::CONTENT_TYPE],
            "application/x-git-upload-pack-advertisement"
        );
        let body = axum::body::to_bytes(result.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(body, "fixture-refs");

        for (repository, service) in [
            ("learner/other", Service::Upload),
            ("learner/repo", Service::Receive),
        ] {
            assert!(matches!(
                forward(
                    &state,
                    &lease,
                    repository,
                    "info/refs",
                    service,
                    request(),
                    upstream
                )
                .await,
                Err(BrokerError::Forbidden(_))
            ));
        }
        state
            .broker
            .revoke_student("stu-1", "operator-a", credentials.as_ref())
            .unwrap();
        assert!(matches!(
            forward(
                &state,
                &lease,
                "learner/repo",
                "info/refs",
                Service::Upload,
                request(),
                upstream
            )
            .await,
            Err(BrokerError::Forbidden(_))
        ));
        state.broker.create_operator_token("operator-a").unwrap();
        assert!(matches!(
            lease_from_headers(&state, &git_headers),
            Err(BrokerError::Unauthorized(_))
        ));
        server.abort();
    }

    #[test]
    fn repository_api_routes_exclude_account_operations_and_traversal() {
        assert_eq!(
            metadata_upstream_path("issues/12/comments").as_deref(),
            Some("issues/12/comments")
        );
        assert_eq!(
            metadata_upstream_path("commits/topic/release/check-runs").as_deref(),
            Some("commits/topic%2Frelease/check-runs")
        );
        for path in [
            "../../user",
            "actions/secrets",
            "commits/../check-runs",
            "commits/%2e%2e/check-runs",
        ] {
            assert!(metadata_upstream_path(path).is_none(), "{path}");
        }
    }

    #[test]
    fn git_transport_accepts_only_smart_http_commands() {
        assert!(Service::parse(&Method::GET, "info/refs", Some("service=git-upload-pack")).is_ok());
        assert!(Service::parse(&Method::POST, "git-receive-pack", None).is_ok());
        assert!(Service::parse(&Method::GET, "objects/info/packs", None).is_err());
        assert!(Service::parse(
            &Method::GET,
            "info/refs",
            Some("service=git-upload-pack&other=1")
        )
        .is_err());
        assert!(repository_parts("learner/..").is_err());
        assert!(repository_parts("learner/repo/extra").is_err());
    }
}
