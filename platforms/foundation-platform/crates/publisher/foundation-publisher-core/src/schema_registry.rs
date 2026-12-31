//! The schema registry: `contracts/schema-registry/registry.json`, read as the
//! connection contract is, from the bytes compiled in.
//!
//! A registered subject's document names its subject and major in `schema_version`
//! (`<subject>.v<major>`) and its revision in `schema_revision`. A subject keeps one revision, the
//! one its producer writes, and a producer here takes them from this file and nothing else.
//! `scripts/schema_registry.py check` holds the file to its rules (a change is
//! the next revision, FULL compatible within the major); this module trusts what that check passed.

use std::sync::OnceLock;

use serde::Deserialize;

const REGISTRY: &str = include_str!("../../../../contracts/schema-registry/registry.json");

#[derive(Debug, Deserialize)]
struct Registry {
    schema_version: u32,
    subjects: Vec<Subject>,
}

/// One registered subject.
#[derive(Debug, Deserialize)]
pub struct Subject {
    /// `foundation-platform.<name>`.
    pub subject: String,
    /// The major the producer writes now.
    pub major: u32,
    owner: Owner,
    revision: Revision,
}

/// Who writes the subject's documents: here a serving surface, which is a top-level block of the
/// connection contract (the industrial-complex documents).
#[derive(Debug, Deserialize)]
struct Owner {
    surface: Option<String>,
}

/// The revision of a subject its producer writes.
#[derive(Debug, Deserialize)]
struct Revision {
    major: u32,
    revision: u32,
    /// Served before the registry under its own string.
    #[serde(default)]
    legacy: bool,
}

impl Subject {
    /// What the producer writes in `schema_revision`: the current revision, once it is one the
    /// registry made (a legacy revision's documents never carried the field).
    #[must_use]
    pub fn written_revision(&self) -> Option<u32> {
        (!self.revision.legacy).then_some(self.revision.revision)
    }
}

fn registry() -> anyhow::Result<&'static Registry> {
    static PARSED: OnceLock<Result<Registry, String>> = OnceLock::new();
    PARSED
        .get_or_init(|| {
            let registry: Registry = serde_json::from_str(REGISTRY)
                .map_err(|error| format!("invalid schema registry: {error}"))?;
            if let Some(subject) = registry
                .subjects
                .iter()
                .find(|subject| subject.revision.major != subject.major)
            {
                return Err(format!(
                    "{}: major {} is not its revision's major {}",
                    subject.subject, subject.major, subject.revision.major
                ));
            }
            if registry.schema_version != 1 {
                return Err(format!(
                    "the schema registry's schema must be 1, got {}",
                    registry.schema_version
                ));
            }
            Ok(registry)
        })
        .as_ref()
        .map_err(|error| anyhow::anyhow!("{error}"))
}

/// The subject a serving surface (a top-level block of the connection contract) owns.
///
/// # Errors
/// Returns an error when the registry cannot be read or lists no subject for `surface`.
pub fn subject_of_surface(surface: &str) -> anyhow::Result<&'static Subject> {
    registry()?
        .subjects
        .iter()
        .find(|subject| subject.owner.surface.as_deref() == Some(surface))
        .ok_or_else(|| {
            anyhow::anyhow!("the schema registry lists no subject for surface {surface}")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_surface_s_subject_says_what_its_documents_carry() -> anyhow::Result<()> {
        let subject = subject_of_surface("industrial_complex_documents")?;
        assert_eq!(
            subject.subject,
            "foundation-platform.industrial_complex_index"
        );
        assert!(
            subject.written_revision().is_some(),
            "a revision of the registry's own is written in its documents"
        );
        assert!(subject_of_surface("no_such_surface").is_err());
        Ok(())
    }
}
