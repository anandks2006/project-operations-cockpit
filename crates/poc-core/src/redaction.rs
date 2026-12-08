//! Secret redaction for logs, diagnostics, event payloads and prompts.
//!
//! This is a last line of defence, not a substitute for never putting
//! secrets into these channels in the first place.

const SECRET_PREFIXES: &[&str] = &[
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "sk-",
    "AKIA",
];

const SECRET_KEYS: &[&str] = &[
    "token",
    "access_token",
    "refresh_token",
    "password",
    "passwd",
    "secret",
    "api_key",
    "apikey",
    "authorization",
    "client_secret",
    "private_key",
];

const REDACTED: &str = "[REDACTED]";

fn looks_secret(token: &str) -> bool {
    let trimmed = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
    SECRET_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix) && trimmed.len() > prefix.len() + 8)
}

fn normalize_key(key: &str) -> String {
    key.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .to_ascii_lowercase()
}

fn is_secret_key(key: &str) -> bool {
    SECRET_KEYS.contains(&normalize_key(key).as_str())
}

/// Redacts `token=abc123` / `password: hunter2` inside a single token.
fn redact_assignment(token: &str) -> Option<String> {
    for separator in ['=', ':'] {
        if let Some((key, value)) = token.split_once(separator) {
            if !value.is_empty() && is_secret_key(key) {
                return Some(format!("{key}{separator}{REDACTED}"));
            }
        }
    }
    None
}

/// Detects a trailing secret key such as `token:` so the following token can
/// be redacted.
fn trailing_secret_key(token: &str) -> bool {
    let trimmed = token.trim_end_matches([':', '=']);
    trimmed.len() != token.len() && is_secret_key(trimmed)
}

/// Redacts token-shaped values and `key=value` secrets while preserving the
/// rest of the text.
pub fn redact_secrets(input: &str) -> String {
    let mut output: Vec<String> = Vec::new();
    let mut in_private_key = false;

    for line in input.lines() {
        if in_private_key {
            if line.contains("END") && line.contains("PRIVATE KEY") {
                in_private_key = false;
                output.push(REDACTED.to_string());
            }
            continue;
        }
        if line.contains("BEGIN") && line.contains("PRIVATE KEY") {
            in_private_key = true;
            output.push(REDACTED.to_string());
            continue;
        }

        let mut redacted_line = String::new();
        let mut pending_secret = false;
        let mut pending_authorization = false;

        for part in line.split_inclusive(char::is_whitespace) {
            let token = part.trim_end_matches(char::is_whitespace);
            let whitespace = &part[token.len()..];

            let rendered = if pending_secret {
                if pending_authorization && token.eq_ignore_ascii_case("bearer") {
                    "Bearer".to_string()
                } else {
                    pending_secret = false;
                    pending_authorization = false;
                    REDACTED.to_string()
                }
            } else if looks_secret(token) {
                REDACTED.to_string()
            } else if let Some(redacted) = redact_assignment(token) {
                redacted
            } else if trailing_secret_key(token) {
                pending_secret = true;
                pending_authorization = normalize_key(token) == "authorization";
                token.to_string()
            } else {
                token.to_string()
            };

            redacted_line.push_str(&rendered);
            redacted_line.push_str(whitespace);
        }
        output.push(redacted_line);
    }

    output.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_github_tokens() {
        let input = "cloning with ghp_abcdefghijklmnopqrstuvwxyz0123456789 now";
        let out = redact_secrets(input);
        assert!(!out.contains("ghp_"));
        assert!(out.contains("[REDACTED]"));
        assert!(out.contains("cloning with"));
    }

    #[test]
    fn redacts_key_value_pairs_and_bearer_headers() {
        let out = redact_secrets("password=hunter2 token: abc123 Authorization: Bearer xyz");
        assert!(!out.contains("hunter2"));
        assert!(!out.contains("abc123"));
        assert!(!out.contains("xyz"));
        assert!(out.contains("password=[REDACTED]"));
    }

    #[test]
    fn redacts_private_key_blocks() {
        let input = "before\n-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA\n-----END RSA PRIVATE KEY-----\nafter";
        let out = redact_secrets(input);
        assert!(!out.contains("MIIEpAIBAAKCAQEA"));
        assert!(out.contains("before"));
        assert!(out.contains("after"));
    }

    #[test]
    fn leaves_ordinary_text_alone() {
        let input = "project student-024 has 3 open pull requests";
        assert_eq!(redact_secrets(input), input);
    }
}
