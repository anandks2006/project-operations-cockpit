use crate::error::GitError;
use serde::{Deserialize, Serialize};
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use std::process::Command;

/// Git author identity. Kept separate from GitHub API authentication.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitIdentity {
    pub name: String,
    pub email: String,
}

impl GitIdentity {
    pub fn display(&self) -> String {
        format!("{} <{}>", self.name, self.email)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitRepoState {
    pub path: String,
    pub branch: Option<String>,
    pub dirty: bool,
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub remote_url: Option<String>,
    pub author_name: Option<String>,
    pub author_email: Option<String>,
}

impl GitRepoState {
    pub fn identity(&self) -> Option<GitIdentity> {
        match (&self.author_name, &self.author_email) {
            (Some(name), Some(email)) => Some(GitIdentity {
                name: name.clone(),
                email: email.clone(),
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitOutcome {
    pub sha: String,
    pub branch: Option<String>,
}

/// Explicit acknowledgement for destructive Git operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmedOperation {
    pub confirmed_by: String,
    pub reason: String,
}

impl ConfirmedOperation {
    pub fn new(
        confirmed_by: impl Into<String>,
        reason: impl Into<String>,
    ) -> Result<Self, GitError> {
        let confirmed_by = confirmed_by.into();
        let reason = reason.into();
        if confirmed_by.trim().is_empty() || reason.trim().is_empty() {
            return Err(GitError::ConfirmationRequired);
        }
        Ok(Self {
            confirmed_by,
            reason,
        })
    }
}

/// Internal Git interface so `git2`, `gix`, or the CLI can be swapped without
/// changing the rest of the product.
pub trait GitEngine {
    fn status(&self, path: &Path) -> Result<GitRepoState, GitError>;
    fn branches(&self, path: &Path) -> Result<Vec<String>, GitError>;
    fn checkout(&self, path: &Path, branch: &str) -> Result<(), GitError>;
    fn create_branch(&self, path: &Path, branch: &str) -> Result<(), GitError>;
    fn stage_all(&self, path: &Path) -> Result<(), GitError>;
    fn commit(
        &self,
        path: &Path,
        message: &str,
        expected_identity: &GitIdentity,
    ) -> Result<CommitOutcome, GitError>;
    fn push(&self, path: &Path, remote: &str, expected_remote_url: &str) -> Result<(), GitError>;
    fn fetch(&self, path: &Path, remote: &str) -> Result<(), GitError>;
    fn pull(&self, path: &Path, remote: &str) -> Result<(), GitError>;
    fn clone_repository(&self, url: &str, destination: &Path) -> Result<(), GitError>;
    fn diff_stat(&self, path: &Path) -> Result<String, GitError>;
    fn log_oneline(&self, path: &Path, limit: usize) -> Result<String, GitError>;
    fn configure_identity(&self, path: &Path, identity: &GitIdentity) -> Result<(), GitError>;
    fn reset_hard(
        &self,
        path: &Path,
        target: &str,
        confirmation: &ConfirmedOperation,
    ) -> Result<(), GitError>;
    fn force_push(
        &self,
        path: &Path,
        remote: &str,
        expected_remote_url: &str,
        confirmation: &ConfirmedOperation,
    ) -> Result<(), GitError>;
}

#[derive(Clone, Debug)]
pub struct CliGitEngine {
    binary: String,
}

impl Default for CliGitEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl CliGitEngine {
    pub fn new() -> Self {
        Self {
            binary: "git".to_string(),
        }
    }

    pub fn with_binary(binary: impl Into<String>) -> Self {
        Self {
            binary: binary.into(),
        }
    }

    pub fn push_through_broker(
        &self,
        path: &Path,
        expected_remote: &str,
        broker_url: &str,
        authorization: &crate::secrets::Secret,
        force: bool,
    ) -> Result<(), GitError> {
        let actual = self.run(path, &["remote", "get-url", "--push", "--all", "origin"])?;
        if normalize_remote(&actual) != normalize_remote(expected_remote) {
            return Err(GitError::RemoteMismatch {
                expected: expected_remote.to_owned(),
                found: actual,
            });
        }
        let branch = self.run(path, &["symbolic-ref", "--short", "HEAD"])?;
        let destination = format!("refs/heads/{branch}");
        let refspec = format!("HEAD:{destination}");
        let mut args = vec!["push".to_owned(), "--no-verify".to_owned()];
        if force {
            let tracking_ref = format!("refs/remotes/origin/{branch}");
            let expected = self
                .run_optional(path, &["rev-parse", "--verify", &tracking_ref])
                .unwrap_or_default();
            args.push(format!("--force-with-lease={destination}:{expected}"));
        }
        args.extend(["--".to_owned(), broker_url.to_owned(), refspec]);
        self.run_broker_git(path, broker_url, authorization, &args)
    }

    pub fn fetch_through_broker(
        &self,
        path: &Path,
        expected_remote: &str,
        broker_url: &str,
        authorization: &crate::secrets::Secret,
        pull: bool,
    ) -> Result<(), GitError> {
        self.verify_fetch_remote(path, expected_remote)?;
        let tracking_ref = if pull {
            let branch = self.run(path, &["symbolic-ref", "--short", "HEAD"])?;
            let remote_key = format!("branch.{branch}.remote");
            let merge_key = format!("branch.{branch}.merge");
            if self
                .run_optional(path, &["config", "--get", &remote_key])
                .is_some_and(|remote| remote != "origin")
            {
                return Err(GitError::Command(
                    "the current branch must track origin".into(),
                ));
            }
            let source = self
                .run_optional(path, &["config", "--get", &merge_key])
                .unwrap_or_else(|| format!("refs/heads/{branch}"));
            let target = source.strip_prefix("refs/heads/").ok_or_else(|| {
                GitError::Command("the upstream must be a branch on origin".into())
            })?;
            Some((source.clone(), format!("refs/remotes/origin/{target}")))
        } else {
            None
        };
        let refspec = tracking_ref.as_ref().map_or_else(
            || "+refs/heads/*:refs/remotes/origin/*".to_owned(),
            |(source, target)| format!("+{source}:{target}"),
        );
        self.run_broker_git(
            path,
            broker_url,
            authorization,
            &[
                "fetch".to_owned(),
                "--no-recurse-submodules".to_owned(),
                "--".to_owned(),
                broker_url.to_owned(),
                refspec,
            ],
        )?;
        if let Some((_, target)) = tracking_ref {
            self.run(path, &["merge", "--ff-only", &target])?;
        }
        Ok(())
    }

    pub fn clone_through_broker(
        &self,
        destination: &Path,
        canonical_remote: &str,
        broker_url: &str,
        authorization: &crate::secrets::Secret,
        identity: Option<&GitIdentity>,
    ) -> Result<(), GitError> {
        if !destination.is_absolute() {
            return Err(GitError::Command(
                "an absolute workspace path is required".into(),
            ));
        }
        let parent = destination.parent().ok_or_else(|| {
            GitError::Command("the workspace must have a parent directory".into())
        })?;
        check_clone_destination(destination)?;
        std::fs::create_dir_all(parent)?;
        let stage = tempfile::Builder::new()
            .prefix(".rivet-clone-")
            .tempdir_in(parent)?;
        self.run_broker_git(
            stage.path(),
            broker_url,
            authorization,
            &[
                "clone".into(),
                "--origin".into(),
                "origin".into(),
                "--no-recurse-submodules".into(),
                "--".into(),
                broker_url.into(),
                "checkout".into(),
            ],
        )?;
        let checkout = stage.path().join("checkout");
        self.run(
            &checkout,
            &["remote", "set-url", "origin", canonical_remote],
        )?;
        if let Some(identity) = identity {
            self.configure_identity(&checkout, identity)?;
        }
        check_clone_destination(destination)?;
        std::fs::rename(checkout, destination)?;
        Ok(())
    }

    pub fn verify_fetch_remote(&self, path: &Path, expected: &str) -> Result<(), GitError> {
        let actual = self.run(path, &["remote", "get-url", "--all", "origin"])?;
        if normalize_remote(&actual) != normalize_remote(expected) {
            return Err(GitError::RemoteMismatch {
                expected: expected.to_owned(),
                found: actual,
            });
        }
        Ok(())
    }

    fn run_broker_git(
        &self,
        path: &Path,
        broker_url: &str,
        authorization: &crate::secrets::Secret,
        args: &[String],
    ) -> Result<(), GitError> {
        let output = Command::new(&self.binary)
            .arg("-C")
            .arg(path)
            .args([
                "-c",
                "credential.helper=",
                "-c",
                "http.followRedirects=false",
                "-c",
                "http.sslVerify=true",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", format!("http.{broker_url}.extraHeader"))
            .env("GIT_CONFIG_VALUE_0", authorization.expose())
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env_remove("GIT_SSL_NO_VERIFY")
            .env_remove("GIT_CURL_VERBOSE")
            .env_remove("GIT_TRACE_CURL")
            .env_remove("GIT_TRACE_PACKET")
            .env_remove("GIT_TRACE")
            .env_remove("GIT_TRACE2")
            .env_remove("GIT_TRACE2_EVENT")
            .env_remove("GIT_TRACE2_PERF")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ALLOW_PROTOCOL", "http:https")
            .output()?;
        if output.status.success() {
            Ok(())
        } else {
            // Git diagnostics may include HTTP headers when tracing is enabled.
            Err(GitError::Command(
                "brokered Git operation failed; check the broker audit log".into(),
            ))
        }
    }

    fn run(&self, path: &Path, args: &[&str]) -> Result<String, GitError> {
        if !path.exists() {
            return Err(GitError::NotARepository(path.display().to_string()));
        }
        let output = Command::new(&self.binary)
            .arg("-C")
            .arg(path)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()?;
        if !output.status.success() {
            return Err(GitError::Command(format!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_string())
    }

    fn run_optional(&self, path: &Path, args: &[&str]) -> Option<String> {
        self.run(path, args).ok().filter(|value| !value.is_empty())
    }

    fn ensure_repository(&self, path: &Path) -> Result<(), GitError> {
        if !path.exists() {
            return Err(GitError::NotARepository(path.display().to_string()));
        }
        let inside = self.run_optional(path, &["rev-parse", "--is-inside-work-tree"]);
        if inside.as_deref() != Some("true") {
            return Err(GitError::NotARepository(path.display().to_string()));
        }
        Ok(())
    }

    fn verify_remote(&self, path: &Path, remote: &str, expected: &str) -> Result<(), GitError> {
        let actual = self.run(path, &["remote", "get-url", "--push", "--all", remote])?;
        if normalize_remote(&actual) != normalize_remote(expected) {
            return Err(GitError::RemoteMismatch {
                expected: expected.to_string(),
                found: actual,
            });
        }
        Ok(())
    }
}

fn check_clone_destination(path: &Path) -> Result<(), GitError> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
        Ok(_) => Err(GitError::Command(
            "choose a workspace path that does not already exist".into(),
        )),
    }
}

fn normalize_remote(url: &str) -> String {
    url.trim()
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .to_string()
}

impl GitEngine for CliGitEngine {
    fn status(&self, path: &Path) -> Result<GitRepoState, GitError> {
        self.ensure_repository(path)?;
        let branch = self
            .run_optional(path, &["rev-parse", "--abbrev-ref", "HEAD"])
            .or_else(|| self.run_optional(path, &["symbolic-ref", "--short", "HEAD"]));
        let porcelain = self.run(path, &["status", "--porcelain"])?;
        let mut staged = 0;
        let mut unstaged = 0;
        let mut untracked = 0;
        for line in porcelain.lines() {
            if line.starts_with("??") {
                untracked += 1;
                continue;
            }
            let mut chars = line.chars();
            if let Some(index) = chars.next() {
                if index != ' ' && index != '?' {
                    staged += 1;
                }
            }
            if let Some(worktree) = chars.next() {
                if worktree != ' ' {
                    unstaged += 1;
                }
            }
        }
        Ok(GitRepoState {
            path: path.display().to_string(),
            branch,
            dirty: !porcelain.is_empty(),
            staged,
            unstaged,
            untracked,
            remote_url: self.run_optional(path, &["remote", "get-url", "origin"]),
            author_name: self.run_optional(path, &["config", "user.name"]),
            author_email: self.run_optional(path, &["config", "user.email"]),
        })
    }

    fn branches(&self, path: &Path) -> Result<Vec<String>, GitError> {
        self.ensure_repository(path)?;
        let out = self.run(path, &["branch", "--format=%(refname:short)"])?;
        Ok(out
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect())
    }

    fn checkout(&self, path: &Path, branch: &str) -> Result<(), GitError> {
        let state = self.status(path)?;
        if state.dirty {
            return Err(GitError::DirtyWorkingTree(path.display().to_string()));
        }
        let exists = self
            .run_optional(
                path,
                &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
            )
            .is_some();
        if !exists {
            return Err(GitError::BranchMissing(branch.to_string()));
        }
        self.run(path, &["checkout", branch])?;
        Ok(())
    }

    fn create_branch(&self, path: &Path, branch: &str) -> Result<(), GitError> {
        self.ensure_repository(path)?;
        self.run(path, &["checkout", "-b", branch])?;
        Ok(())
    }

    fn stage_all(&self, path: &Path) -> Result<(), GitError> {
        self.ensure_repository(path)?;
        self.run(path, &["add", "-A"])?;
        Ok(())
    }

    fn commit(
        &self,
        path: &Path,
        message: &str,
        expected_identity: &GitIdentity,
    ) -> Result<CommitOutcome, GitError> {
        if message.trim().is_empty() {
            return Err(GitError::Command(
                "commit message must not be empty".to_string(),
            ));
        }
        let state = self.status(path)?;
        let found = state.identity().ok_or_else(|| GitError::IdentityMismatch {
            expected: expected_identity.display(),
            found: "<unconfigured>".to_string(),
        })?;
        if found != *expected_identity {
            return Err(GitError::IdentityMismatch {
                expected: expected_identity.display(),
                found: found.display(),
            });
        }
        self.run(path, &["commit", "-m", message])?;
        let sha = self.run(path, &["rev-parse", "HEAD"])?;
        let branch = self.run_optional(path, &["rev-parse", "--abbrev-ref", "HEAD"]);
        Ok(CommitOutcome { sha, branch })
    }

    fn push(&self, path: &Path, remote: &str, expected_remote_url: &str) -> Result<(), GitError> {
        self.verify_remote(path, remote, expected_remote_url)?;
        self.run(path, &["push", remote, "HEAD"])?;
        Ok(())
    }

    fn fetch(&self, path: &Path, remote: &str) -> Result<(), GitError> {
        self.run(path, &["fetch", remote])?;
        Ok(())
    }

    fn pull(&self, path: &Path, remote: &str) -> Result<(), GitError> {
        self.run(path, &["pull", "--ff-only", remote])?;
        Ok(())
    }

    fn clone_repository(&self, url: &str, destination: &Path) -> Result<(), GitError> {
        if destination.exists()
            && std::fs::read_dir(destination)
                .map(|mut entries| entries.next().is_some())
                .unwrap_or(true)
        {
            return Err(GitError::Command(format!(
                "destination already exists and is not empty: {}",
                destination.display()
            )));
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let output = Command::new(&self.binary)
            .args(["clone", url])
            .arg(destination)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()?;
        if !output.status.success() {
            return Err(GitError::Command(format!(
                "git clone failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(())
    }

    fn diff_stat(&self, path: &Path) -> Result<String, GitError> {
        self.run(path, &["diff", "--stat"])
    }

    fn log_oneline(&self, path: &Path, limit: usize) -> Result<String, GitError> {
        self.run(path, &["log", "--oneline", &format!("-{limit}")])
    }

    fn configure_identity(&self, path: &Path, identity: &GitIdentity) -> Result<(), GitError> {
        self.ensure_repository(path)?;
        self.run(path, &["config", "user.name", &identity.name])?;
        self.run(path, &["config", "user.email", &identity.email])?;
        Ok(())
    }

    fn reset_hard(
        &self,
        path: &Path,
        target: &str,
        confirmation: &ConfirmedOperation,
    ) -> Result<(), GitError> {
        if confirmation.confirmed_by.trim().is_empty() || confirmation.reason.trim().is_empty() {
            return Err(GitError::ConfirmationRequired);
        }
        self.run(path, &["reset", "--hard", target])?;
        Ok(())
    }

    fn force_push(
        &self,
        path: &Path,
        remote: &str,
        expected_remote_url: &str,
        confirmation: &ConfirmedOperation,
    ) -> Result<(), GitError> {
        if confirmation.confirmed_by.trim().is_empty() || confirmation.reason.trim().is_empty() {
            return Err(GitError::ConfirmationRequired);
        }
        self.verify_remote(path, remote, expected_remote_url)?;
        // --force-with-lease is preferred over --force: it refuses to discard
        // commits that appeared on the remote since the last fetch.
        self.run(path, &["push", "--force-with-lease", remote, "HEAD"])?;
        Ok(())
    }
}

#[cfg(test)]
fn git(path: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .output()
        .expect("git must be available in the test environment");
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_string()
}

#[cfg(test)]
fn init_repo(dir: &Path) -> PathBuf {
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let output = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["init", "-b", "main"])
        .output()
        .unwrap();
    assert!(output.status.success());
    git(&repo, &["config", "user.name", "Operator A"]);
    git(&repo, &["config", "user.email", "operator-a@example.test"]);
    repo
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> CliGitEngine {
        CliGitEngine::new()
    }

    fn identity() -> GitIdentity {
        GitIdentity {
            name: "Operator A".to_string(),
            email: "operator-a@example.test".to_string(),
        }
    }

    #[test]
    fn dirty_trees_block_branch_switches() {
        let dir = tempfile::tempdir().unwrap();
        let repo = init_repo(dir.path());
        std::fs::write(repo.join("main.rs"), "fn main() {}").unwrap();
        let state = engine().status(&repo).unwrap();
        assert!(state.dirty);
        assert_eq!(state.untracked, 1);

        let err = engine().checkout(&repo, "main").unwrap_err();
        assert!(matches!(err, GitError::DirtyWorkingTree(_)));
    }

    #[test]
    fn commits_refuse_the_wrong_identity() {
        let dir = tempfile::tempdir().unwrap();
        let repo = init_repo(dir.path());
        std::fs::write(repo.join("main.rs"), "fn main() {}").unwrap();
        engine().stage_all(&repo).unwrap();

        let wrong = GitIdentity {
            name: "Operator B".to_string(),
            email: "operator-b@example.test".to_string(),
        };
        let err = engine().commit(&repo, "initial", &wrong).unwrap_err();
        assert!(matches!(err, GitError::IdentityMismatch { .. }));

        let outcome = engine().commit(&repo, "initial", &identity()).unwrap();
        assert!(!outcome.sha.is_empty());
        assert_eq!(outcome.branch.as_deref(), Some("main"));
        assert!(!engine().status(&repo).unwrap().dirty);
    }

    #[test]
    fn identity_can_be_configured_per_repository() {
        let dir = tempfile::tempdir().unwrap();
        let repo = init_repo(dir.path());
        let other = GitIdentity {
            name: "Student 24".to_string(),
            email: "student-024@example.test".to_string(),
        };
        engine().configure_identity(&repo, &other).unwrap();
        let state = engine().status(&repo).unwrap();
        assert_eq!(state.identity(), Some(other));
    }

    #[test]
    fn branches_can_be_created_and_switched_safely() {
        let dir = tempfile::tempdir().unwrap();
        let repo = init_repo(dir.path());
        std::fs::write(repo.join("main.rs"), "fn main() {}").unwrap();
        engine().stage_all(&repo).unwrap();
        engine().commit(&repo, "initial", &identity()).unwrap();

        engine().create_branch(&repo, "feature").unwrap();
        assert_eq!(
            engine().status(&repo).unwrap().branch.as_deref(),
            Some("feature")
        );
        let branches = engine().branches(&repo).unwrap();
        assert!(branches.contains(&"feature".to_string()));
        assert!(branches.contains(&"main".to_string()));
        engine().checkout(&repo, "main").unwrap();
        assert_eq!(
            engine().status(&repo).unwrap().branch.as_deref(),
            Some("main")
        );
        assert!(matches!(
            engine().checkout(&repo, "missing"),
            Err(GitError::BranchMissing(_))
        ));
    }

    #[test]
    fn push_verifies_the_remote_before_sending() {
        let dir = tempfile::tempdir().unwrap();
        let repo = init_repo(dir.path());
        std::fs::write(repo.join("main.rs"), "fn main() {}").unwrap();
        engine().stage_all(&repo).unwrap();
        engine().commit(&repo, "initial", &identity()).unwrap();

        let bare = dir.path().join("remote.git");
        let output = Command::new("git")
            .args(["init", "--bare"])
            .arg(&bare)
            .output()
            .unwrap();
        assert!(output.status.success());
        git(
            &repo,
            &["remote", "add", "origin", &bare.display().to_string()],
        );

        let err = engine()
            .push(&repo, "origin", "https://github.com/someone/else.git")
            .unwrap_err();
        assert!(matches!(err, GitError::RemoteMismatch { .. }));

        engine()
            .push(&repo, "origin", &bare.display().to_string())
            .unwrap();
    }

    #[test]
    fn clone_copies_a_local_repository() {
        let dir = tempfile::tempdir().unwrap();
        let repo = init_repo(dir.path());
        std::fs::write(repo.join("main.rs"), "fn main() {}").unwrap();
        engine().stage_all(&repo).unwrap();
        engine().commit(&repo, "initial", &identity()).unwrap();

        let destination = dir.path().join("clone");
        engine()
            .clone_repository(&repo.display().to_string(), &destination)
            .unwrap();
        assert!(destination.join("main.rs").exists());
        // Cloning into a non-empty destination is refused.
        assert!(engine()
            .clone_repository(&repo.display().to_string(), &destination)
            .is_err());
    }

    #[test]
    fn destructive_operations_require_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let repo = init_repo(dir.path());
        std::fs::write(repo.join("main.rs"), "fn main() {}").unwrap();
        engine().stage_all(&repo).unwrap();
        engine().commit(&repo, "initial", &identity()).unwrap();
        std::fs::write(repo.join("main.rs"), "changed").unwrap();

        let empty = ConfirmedOperation {
            confirmed_by: String::new(),
            reason: String::new(),
        };
        assert!(matches!(
            engine().reset_hard(&repo, "HEAD", &empty),
            Err(GitError::ConfirmationRequired)
        ));

        let confirmed = ConfirmedOperation::new("operator-a", "discard local experiment").unwrap();
        engine().reset_hard(&repo, "HEAD", &confirmed).unwrap();
        assert!(!engine().status(&repo).unwrap().dirty);
    }
}
