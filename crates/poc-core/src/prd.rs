//! Deterministic extraction of requirement candidates from a PRD document.
//!
//! Heuristic, not AI-based: a heading becomes a candidate when its section
//! declares a priority or contains an explicit requirement id. Ids are stable
//! for the same document so re-importing is idempotent.

use crate::requirements::Priority;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedRequirement {
    pub id: String,
    pub title: String,
    pub description: String,
    pub priority: Priority,
    pub source_line: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrdChangeKind {
    Added,
    Removed,
    Changed,
    Unchanged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrdDiffEntry {
    pub id: String,
    pub title: String,
    pub change: PrdChangeKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrdDiff {
    pub added: Vec<PrdDiffEntry>,
    pub removed: Vec<PrdDiffEntry>,
    pub changed: Vec<PrdDiffEntry>,
    pub unchanged: usize,
}

impl PrdDiff {
    pub fn has_changes(&self) -> bool {
        !self.added.is_empty() || !self.removed.is_empty() || !self.changed.is_empty()
    }
}

fn diff_entry(requirement: &ParsedRequirement, change: PrdChangeKind) -> PrdDiffEntry {
    PrdDiffEntry {
        id: requirement.id.clone(),
        title: requirement.title.clone(),
        change,
    }
}

/// Compares the requirement candidates of two PRD revisions by stable id.
pub fn diff_requirements(previous: &str, next: &str) -> PrdDiff {
    let previous_requirements = parse_requirements(previous);
    let next_requirements = parse_requirements(next);
    let previous_by_id: HashMap<&str, &ParsedRequirement> = previous_requirements
        .iter()
        .map(|requirement| (requirement.id.as_str(), requirement))
        .collect();
    let next_by_id: HashMap<&str, &ParsedRequirement> = next_requirements
        .iter()
        .map(|requirement| (requirement.id.as_str(), requirement))
        .collect();

    let mut diff = PrdDiff::default();
    for requirement in &next_requirements {
        match previous_by_id.get(requirement.id.as_str()) {
            None => diff
                .added
                .push(diff_entry(requirement, PrdChangeKind::Added)),
            Some(previous) => {
                let changed = previous.title != requirement.title
                    || previous.description != requirement.description
                    || previous.priority != requirement.priority;
                if changed {
                    diff.changed
                        .push(diff_entry(requirement, PrdChangeKind::Changed));
                } else {
                    diff.unchanged += 1;
                }
            }
        }
    }
    for requirement in &previous_requirements {
        if !next_by_id.contains_key(requirement.id.as_str()) {
            diff.removed
                .push(diff_entry(requirement, PrdChangeKind::Removed));
        }
    }
    diff
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let level = trimmed.chars().take_while(|c| *c == '#').count();
    if level == 0 || level > 4 {
        return None;
    }
    let rest = &trimmed[level..];
    rest.strip_prefix(' ').map(|text| (level, text.trim()))
}

fn requirement_id_token(token: &str) -> Option<String> {
    let token = token.trim_matches('.');
    let (prefix, suffix) = token.split_once('-')?;
    if prefix.len() >= 2
        && prefix
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && !suffix.is_empty()
        && suffix.chars().all(|c| c.is_ascii_digit())
    {
        Some(token.to_string())
    } else {
        None
    }
}

/// Extracts unique requirement ids (`AUTH-001`) from free text such as a PR
/// title/body or a commit message, preserving order.
pub fn extract_requirement_ids(text: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for token in
        text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'))
    {
        if let Some(id) = requirement_id_token(token) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids
}

fn extract_requirement_id(text: &str) -> Option<String> {
    extract_requirement_ids(text).into_iter().next()
}

fn extract_priority(body: &str) -> Option<Priority> {
    for line in body.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(index) = lower.find("priority") {
            let rest = &line[index + "priority".len()..];
            for priority in [Priority::P0, Priority::P1, Priority::P2] {
                if rest.contains(priority.as_str()) {
                    return Some(priority);
                }
            }
        }
    }
    None
}

fn leading_number(heading: &str) -> Option<String> {
    let token = heading.split_whitespace().next()?.trim_end_matches('.');
    if !token.is_empty() && token.chars().all(|c| c.is_ascii_digit() || c == '.') {
        Some(token.to_string())
    } else {
        None
    }
}

fn slugify(text: &str) -> String {
    let mut slug = String::new();
    for word in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if word.is_empty() {
            continue;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.extend(word.chars().map(|c| c.to_ascii_uppercase()));
        if slug.len() > 40 {
            break;
        }
    }
    if slug.is_empty() {
        "UNTITLED".to_string()
    } else {
        slug
    }
}

fn clean_heading(heading: &str) -> String {
    let mut text = heading.trim();
    if let Some(number) = leading_number(text) {
        text = text[number.len()..].trim_start();
    }
    text.replace(['*', '`'], "").trim().to_string()
}

fn clean_description(body: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for line in body.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("priority")
            && (lower.contains("p0") || lower.contains("p1") || lower.contains("p2"))
        {
            continue;
        }
        kept.push(line.trim_end());
    }
    let joined = kept.join("\n");
    let mut collapsed = String::new();
    let mut blank_run = 0;
    for line in joined.lines() {
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        collapsed.push_str(line);
        collapsed.push('\n');
    }
    let trimmed = collapsed.trim();
    trimmed.chars().take(8000).collect()
}

/// Extracts requirement candidates from a PRD in document order.
pub fn parse_requirements(markdown: &str) -> Vec<ParsedRequirement> {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut candidates = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let Some((_level, heading_text)) = heading(lines[index]) else {
            index += 1;
            continue;
        };
        // A section's own body ends at the next heading of any level; nested
        // sections are evaluated separately so a parent never inherits a
        // child's priority.
        let mut end = index + 1;
        while end < lines.len() {
            if heading(lines[end]).is_some() {
                break;
            }
            end += 1;
        }
        let body = lines[index + 1..end].join("\n");
        let priority = extract_priority(&body);
        let explicit_id = extract_requirement_id(heading_text);
        if priority.is_some() || explicit_id.is_some() {
            let id = explicit_id.unwrap_or_else(|| match leading_number(heading_text) {
                Some(number) => format!("REQ-{number}"),
                None => format!("REQ-{}", slugify(heading_text)),
            });
            candidates.push(ParsedRequirement {
                id,
                title: clean_heading(heading_text),
                description: clean_description(&body),
                priority: priority.unwrap_or(Priority::P1),
                source_line: index + 1,
            });
        }
        index = end;
    }

    // Stable de-duplication of derived ids.
    let mut seen: HashMap<String, u32> = HashMap::new();
    for candidate in &mut candidates {
        let count = seen.entry(candidate.id.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            candidate.id = format!("{}-{}", candidate.id, count);
        }
    }
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
# Product

## 7. Functional requirements

### 7.1 Operations dashboard

**Priority: P0**

The dashboard shows counts.

### 7.2 Notification centre

Some prose without a priority.

### AUTH-001 Login service

Operators sign in with individual accounts.

### 7.8 PRD traceability

**Priority: P1**

Requirements are versioned.

#### 7.8.1 Sub detail without priority

Ignored.

## 9. Security

### Input handling

**Priority: P2**

Treat repository content as untrusted.
"#;

    #[test]
    fn extracts_prioritized_and_explicitly_identified_sections() {
        let parsed = parse_requirements(SAMPLE);
        let ids: Vec<&str> = parsed
            .iter()
            .map(|requirement| requirement.id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec!["REQ-7.1", "AUTH-001", "REQ-7.8", "REQ-INPUT-HANDLING"]
        );
        assert_eq!(parsed[0].priority, Priority::P0);
        assert_eq!(parsed[0].title, "Operations dashboard");
        assert!(parsed[0]
            .description
            .contains("The dashboard shows counts."));
        assert!(!parsed[0].description.contains("Priority"));
        assert_eq!(parsed[2].priority, Priority::P1);
    }

    #[test]
    fn parsing_is_stable_and_deduplicates_ids() {
        let first = parse_requirements(SAMPLE);
        let second = parse_requirements(SAMPLE);
        assert_eq!(first, second);

        let duplicated = "### 7.1 Alpha\n\n**Priority: P0**\n\n### 7.1 Beta\n\n**Priority: P1**\n";
        let parsed = parse_requirements(duplicated);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id, "REQ-7.1");
        assert_eq!(parsed[1].id, "REQ-7.1-2");
    }

    #[test]
    fn extracts_requirement_ids_from_free_text() {
        assert_eq!(
            super::extract_requirement_ids("Closes AUTH-001 and fixes CMP-002; AUTH-001 again"),
            vec!["AUTH-001", "CMP-002"]
        );
        assert!(super::extract_requirement_ids("no ids here").is_empty());
    }

    #[test]
    fn prd_diffs_report_added_removed_and_changed() {
        let previous = "### 7.1 A\n\n**Priority: P0**\n\nold text\n\n### 7.2 B\n\n**Priority: P1**\n\nsame text\n";
        let next =
            "### 7.1 A\n\n**Priority: P0**\n\nnew text\n\n### 7.3 C\n\n**Priority: P2**\n\nadded\n";
        let diff = diff_requirements(previous, next);
        assert!(diff.has_changes());
        assert_eq!(diff.changed.len(), 1);
        assert_eq!(diff.changed[0].id, "REQ-7.1");
        assert_eq!(diff.removed.len(), 1);
        assert_eq!(diff.removed[0].id, "REQ-7.2");
        assert_eq!(diff.added.len(), 1);
        assert_eq!(diff.added[0].id, "REQ-7.3");
        assert_eq!(diff.unchanged, 0);
    }

    #[test]
    fn plain_documents_without_priorities_yield_nothing() {
        assert!(parse_requirements("# Notes\n\nJust prose.\n").is_empty());
    }
}
