//! Safe import for Google Forms student-intake CSV exports.

use poc_core::ids::StudentId;

const MAX_ROWS: usize = 500;
const MAX_FIELD_BYTES: usize = 4_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntakeStudent {
    pub row: usize,
    pub id: Option<StudentId>,
    pub display_name: String,
    pub alias: Option<String>,
    pub contact_ref: Option<String>,
    pub github_username: Option<String>,
    pub github_profile_url: Option<String>,
    pub project_selections: Vec<String>,
    pub intake_status: Option<String>,
}

fn records(input: &str) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut closed_quote = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                    closed_quote = true;
                }
            } else {
                field.push(ch);
            }
            continue;
        }

        if closed_quote {
            match ch {
                ',' => {
                    row.push(std::mem::take(&mut field));
                    closed_quote = false;
                }
                '\r' | '\n' => {
                    row.push(std::mem::take(&mut field));
                    if !row.iter().all(|value| value.trim().is_empty()) {
                        rows.push(std::mem::take(&mut row));
                    } else {
                        row.clear();
                    }
                    if ch == '\r' && chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    closed_quote = false;
                }
                value if value.is_whitespace() => {}
                _ => return Err("invalid CSV quoting".to_string()),
            }
            continue;
        }

        match ch {
            '"' if field.is_empty() => quoted = true,
            '"' => return Err("invalid CSV quoting".to_string()),
            ',' => row.push(std::mem::take(&mut field)),
            '\r' | '\n' => {
                row.push(std::mem::take(&mut field));
                if !row.iter().all(|value| value.trim().is_empty()) {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
                if ch == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            _ => field.push(ch),
        }
    }

    if quoted {
        return Err("unterminated quoted CSV field".to_string());
    }
    if !field.is_empty() || !row.is_empty() || closed_quote {
        row.push(field);
        if !row.iter().all(|value| value.trim().is_empty()) {
            rows.push(row);
        }
    }
    Ok(rows)
}

fn normalize_header(value: &str) -> String {
    let mut normalized = String::new();
    let mut separator = false;
    for ch in value.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            if separator && !normalized.is_empty() {
                normalized.push('_');
            }
            normalized.push(ch);
            separator = false;
        } else {
            separator = true;
        }
    }
    normalized
}

fn canonical_header(value: &str) -> Result<Option<&'static str>, String> {
    let header = normalize_header(value);
    if [
        "password",
        "passwd",
        "token",
        "secret",
        "cookie",
        "recovery_code",
        "oauth_code",
        "authorization_code",
        "session",
        "otp",
        "two_factor_code",
    ]
    .iter()
    .any(|part| header.contains(part))
    {
        return Err("CSV contains a credential-like column; remove it before importing".into());
    }
    Ok(match header.as_str() {
        "id" | "student_id" | "internal_student_id" | "student_number" => Some("id"),
        "name" | "student_name" | "full_name" | "display_name" => Some("display_name"),
        "alias" | "preferred_name" => Some("alias"),
        "contact" | "contact_ref" | "contact_reference" | "email" | "phone" => Some("contact_ref"),
        "github" | "github_username" | "github_login" | "github_handle" => Some("github_username"),
        "github_url" | "github_profile_url" => Some("github_profile_url"),
        "project" | "project_id" | "project_ids" | "project_selection" | "selected_project" => {
            Some("project_selection")
        }
        "consent" | "consent_status" | "contact_status" | "intake_status" => Some("intake_status"),
        _ => None,
    })
}

fn contains_secret(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    [
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "password=",
        "access_token=",
        "authorization_code=",
        "session_cookie=",
        "-----begin private key-----",
        "bearer ",
    ]
    .iter()
    .any(|marker| value.contains(marker))
}

fn valid_github_username(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 39
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
}

fn github_profile(value: &str) -> Result<(String, String), String> {
    let value = value.trim().trim_end_matches('/');
    let login = value
        .strip_prefix("https://github.com/")
        .ok_or_else(|| "GitHub profile URL must use https://github.com/<username>".to_string())?;
    if login.contains('/')
        || login.contains('?')
        || login.contains('#')
        || !valid_github_username(login)
    {
        return Err("GitHub profile URL must point to one valid account".to_string());
    }
    Ok((login.to_string(), format!("https://github.com/{login}")))
}

pub fn parse(input: &str) -> Result<Vec<IntakeStudent>, String> {
    if input.len() > 1_000_000 {
        return Err("CSV is larger than the 1 MB import limit".into());
    }
    let input = input.trim_start_matches('\u{feff}');
    let mut rows = records(input)?;
    if rows.len() < 2 {
        return Err("CSV must contain a header and at least one student row".into());
    }
    let headers = rows.remove(0);
    let mut columns = std::collections::HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for (index, header) in headers.iter().enumerate() {
        if let Some(name) = canonical_header(header)? {
            if !seen.insert(name) {
                return Err(format!("CSV has more than one column for `{name}`"));
            }
            columns.insert(name, index);
        }
    }
    if !columns.contains_key("display_name") {
        return Err("CSV needs a Student name or Name column".to_string());
    }

    if rows.len() > MAX_ROWS {
        return Err(format!("CSV exceeds the {MAX_ROWS}-student import limit"));
    }
    let mut result = Vec::with_capacity(rows.len());
    let mut ids = std::collections::HashSet::new();
    for (index, row) in rows.into_iter().enumerate() {
        let row_number = index + 2;
        if row.len() != headers.len() {
            return Err(format!(
                "CSV row {row_number} has the wrong number of fields"
            ));
        }
        if row.iter().any(|value| value.len() > MAX_FIELD_BYTES) {
            return Err(format!(
                "CSV row {row_number} has a field over the 4 KB limit"
            ));
        }
        if row.iter().any(|value| contains_secret(value)) {
            return Err(format!("CSV row {row_number} appears to contain an authentication secret; remove it before importing"));
        }
        let get = |key: &str| {
            columns
                .get(key)
                .and_then(|column| row.get(*column))
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
        };
        let display_name = get("display_name")
            .ok_or_else(|| format!("CSV row {row_number} has no student name"))?;
        if display_name.len() > 200 {
            return Err(format!(
                "CSV row {row_number} has a student name over 200 characters"
            ));
        }
        let id = get("id")
            .map(|value| {
                StudentId::new(value)
                    .map_err(|_| format!("CSV row {row_number} has an invalid student ID"))
            })
            .transpose()?;
        if let Some(id) = &id {
            if !ids.insert(id.to_string()) {
                return Err(format!(
                    "CSV contains the student ID from row {row_number} more than once"
                ));
            }
        }

        let mut username = get("github_username").map(str::to_string);
        let mut profile_url = get("github_profile_url").map(str::to_string);
        if let Some(url) = profile_url.as_deref() {
            let (url_login, canonical_url) = github_profile(url)
                .map_err(|_| format!("CSV row {row_number} has an invalid GitHub profile URL"))?;
            if username
                .as_deref()
                .is_some_and(|login| !login.eq_ignore_ascii_case(&url_login))
            {
                return Err(format!(
                    "CSV row {row_number} has mismatched GitHub username and profile URL"
                ));
            }
            username.get_or_insert(url_login);
            profile_url = Some(canonical_url);
        }
        if username
            .as_deref()
            .is_some_and(|login| !valid_github_username(login))
        {
            return Err(format!(
                "CSV row {row_number} has an invalid GitHub username"
            ));
        }
        let project_selections = get("project_selection")
            .map(|value| {
                value
                    .split([';', '|'])
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let intake_status = get("intake_status")
            .map(str::to_string)
            .map(|value| {
                if value.len() <= 100 {
                    Ok(value)
                } else {
                    Err(format!(
                        "CSV row {row_number} has an intake status over 100 characters"
                    ))
                }
            })
            .transpose()?;

        result.push(IntakeStudent {
            row: row_number,
            id,
            display_name: display_name.to_string(),
            alias: get("alias").map(str::to_string),
            contact_ref: get("contact_ref").map(str::to_string),
            github_username: username,
            github_profile_url: profile_url,
            project_selections,
            intake_status,
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_google_forms_csv_fields_and_quoted_commas() {
        let parsed = parse("Student Name,Contact,GitHub Username,Project,Consent Status\r\n\"Doe, Jane\",jane@example.test,jane,Compiler,consented\r\n").unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].display_name, "Doe, Jane");
        assert_eq!(parsed[0].contact_ref.as_deref(), Some("jane@example.test"));
        assert_eq!(parsed[0].project_selections, ["Compiler"]);
        assert_eq!(parsed[0].intake_status.as_deref(), Some("consented"));
    }

    #[test]
    fn rejects_secret_columns_and_token_values_without_echoing_them() {
        let error = parse("Name,Password\nJane,secret-value\n").unwrap_err();
        assert!(error.contains("credential-like column"));
        assert!(!error.contains("secret-value"));
        let error = parse("Name,Notes\nJane,ghp_exampletoken\n").unwrap_err();
        assert!(error.contains("authentication secret"));
        assert!(!error.contains("ghp_exampletoken"));
    }

    #[test]
    fn validates_row_width_profile_urls_and_duplicate_ids() {
        assert!(parse("Name,Contact\nJane\n").is_err());
        assert!(parse("Name,GitHub URL\nJane,http://github.com/jane\n").is_err());
        assert!(parse("Student ID,Name\nstudent-1,A\nstudent-1,B\n").is_err());
    }
}
