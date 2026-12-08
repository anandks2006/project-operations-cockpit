use crate::error::IdError;

const MAX_ID_LEN: usize = 128;

fn validate_id(value: &str) -> Result<(), IdError> {
    if value.is_empty() {
        return Err(IdError::Empty);
    }
    if value.len() > MAX_ID_LEN {
        return Err(IdError::TooLong {
            max: MAX_ID_LEN,
            length: value.len(),
        });
    }
    if !value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        return Err(IdError::InvalidCharacter {
            value: value.to_string(),
        });
    }
    Ok(())
}

macro_rules! string_id {
    ($name:ident, $label:literal) => {
        #[doc = concat!("Stable identifier for a ", $label, ".")]
        #[derive(
            Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash,
            serde::Serialize, serde::Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
                let value = value.into();
                validate_id(&value)?;
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }

            pub fn into_inner(self) -> String {
                self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<&str> for $name {
            type Error = IdError;
            fn try_from(value: &str) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdError;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }
    };
}

string_id!(StudentId, "student");
string_id!(ProjectId, "project");
string_id!(RequirementId, "requirement");
string_id!(RepositoryId, "repository");
string_id!(ActionItemId, "action item");
string_id!(MilestoneId, "milestone");
string_id!(NoteId, "handoff note");
string_id!(VerificationId, "verification record");
string_id!(ActivityId, "activity record");
string_id!(WorkspaceId, "workspace");

impl ProjectId {
    /// Generates a stable internal project id that does not depend on a
    /// repository name or a student's display name.
    pub fn generate() -> Self {
        Self(format!("proj-{}", uuid::Uuid::new_v4().simple()))
    }
}

impl StudentId {
    pub fn generate() -> Self {
        Self(format!("student-{}", uuid::Uuid::new_v4().simple()))
    }
}

impl RepositoryId {
    pub fn generate() -> Self {
        Self(format!("repo-{}", uuid::Uuid::new_v4().simple()))
    }
}

impl MilestoneId {
    pub fn generate() -> Self {
        Self(format!("ms-{}", uuid::Uuid::new_v4().simple()))
    }
}

impl NoteId {
    pub fn generate() -> Self {
        Self(format!("note-{}", uuid::Uuid::new_v4().simple()))
    }
}

impl ActionItemId {
    pub fn generate() -> Self {
        Self(format!("act-{}", uuid::Uuid::new_v4().simple()))
    }
}

impl VerificationId {
    pub fn generate() -> Self {
        Self(format!("ver-{}", uuid::Uuid::new_v4().simple()))
    }
}

impl ActivityId {
    pub fn generate() -> Self {
        Self(format!("evt-{}", uuid::Uuid::new_v4().simple()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_stable_identifier_shapes() {
        assert!(StudentId::new("student-024").is_ok());
        assert!(ProjectId::new("student-024-project").is_ok());
        assert!(RequirementId::new("AUTH-001").is_ok());
        assert!(ProjectId::new(ProjectId::generate().as_str()).is_ok());
    }

    #[test]
    fn rejects_empty_and_unsafe_identifiers() {
        assert_eq!(StudentId::new(""), Err(IdError::Empty));
        assert!(matches!(
            StudentId::new("student 024"),
            Err(IdError::InvalidCharacter { .. })
        ));
        assert!(matches!(
            StudentId::new("student/024"),
            Err(IdError::InvalidCharacter { .. })
        ));
        assert!(matches!(
            StudentId::new("a".repeat(MAX_ID_LEN + 1)),
            Err(IdError::TooLong { .. })
        ));
    }

    #[test]
    fn ids_are_transparent_in_json() {
        let id = StudentId::new("student-024").unwrap();
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"student-024\"");
        let back: StudentId = serde_json::from_str("\"student-024\"").unwrap();
        assert_eq!(back, id);
    }
}
