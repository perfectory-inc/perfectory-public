//! The schema registry (root ADR-0336): `contracts/schema-registry/registry.json`, read as the
//! connection contract is, from the bytes compiled in.
//!
//! A registered subject's document names its subject and major in `schema_version`
//! (`<subject>.v<major>`) and its revision in `schema_revision`; the strings documents were served
//! under before the registry stay readable as the revision's `aliases`. A subject keeps one revision,
//! the one its producer writes (root ADR-0336, 2026-12-15 addendum). Every reader here (the bake's
//! patch decision, the serving monitor, the manifest record, the gateway ask before a new major)
//! takes the subject and the major from this file and nothing else, so a revision of the same major
//! changes no reader. `scripts/schema_registry.py check` holds the file to its rules (a change is
//! the next revision, FULL compatible within the major); this module trusts what that check passed.

use std::{collections::BTreeMap, sync::OnceLock};

use anyhow::Context;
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

/// Who writes the subject's documents: a by-PNU lane, or a serving surface that is a top-level block
/// of the connection contract (root ADR-0456: the industrial-complex documents).
#[derive(Debug, Deserialize)]
struct Owner {
    lane: Option<String>,
    surface: Option<String>,
    /// The part of the lane's documents the subject is the schema of (the building pages), when it
    /// is not the documents themselves.
    part: Option<String>,
}

/// The revision of a subject its producer writes.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Revision {
    pub major: u32,
    pub revision: u32,
    /// What its documents carry in `schema_version`.
    pub schema_version: String,
    /// Served before the registry under its own string, which stays an alias of its major.
    #[serde(default)]
    pub legacy: bool,
    /// The other strings of the major that stored documents were served under before the registry.
    #[serde(default)]
    pub aliases: Vec<String>,
}

impl Subject {
    /// The revision the producer writes, the subject's only one.
    #[must_use]
    pub const fn current(&self) -> &Revision {
        &self.revision
    }

    /// Every `schema_version` a document of the subject may carry: `<subject>.v<major>`, the string
    /// the producer writes, then the aliases documents were served under before the registry.
    #[must_use]
    pub fn wire_versions(&self) -> Vec<String> {
        let mut found = vec![format!("{}.v{}", self.subject, self.major)];
        for string in std::iter::once(&self.revision.schema_version).chain(&self.revision.aliases) {
            if !found.contains(string) {
                found.push(string.clone());
            }
        }
        found
    }

    /// Whether a `schema_version` is one of this subject's.
    #[must_use]
    pub fn reads(&self, schema_version: &str) -> bool {
        self.wire_versions().iter().any(|v| v == schema_version)
    }

    /// What the producer writes in `schema_revision`: the current revision, once it is one the
    /// registry made (a legacy revision's documents never carried the field).
    #[must_use]
    pub fn written_revision(&self) -> Option<u32> {
        let current = self.current();
        (!current.legacy).then_some(current.revision)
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

/// The subject of a by-PNU lane's documents, when the registry lists one.
///
/// # Errors
/// Returns an error when the registry cannot be read.
pub fn subject_of_lane(lane: &str) -> anyhow::Result<Option<&'static Subject>> {
    Ok(registry()?.subjects.iter().find(|subject| {
        subject.owner.lane.as_deref() == Some(lane) && subject.owner.part.is_none()
    }))
}

/// The JSON Schema of `lane`'s documents at its subject's current revision, as the registry's file
/// holds it (compiled in by `scripts/schema_registry.py generate`); `None` for a lane the registry
/// does not list.
#[must_use]
pub fn lane_document_schema(lane: &str) -> Option<&'static str> {
    crate::host_document_schemas::LANE_DOCUMENT_SCHEMAS
        .iter()
        .find(|(name, _)| *name == lane)
        .map(|(_, schema)| *schema)
}

/// Holds one rendered document of `lane` to the JSON Schema of its subject's current revision (root
/// ADR-0336, 2026-12-15 addendum): every document the bake renders passes here before it is written,
/// so a document the registry does not promise fails the run with its key. A lane the registry lists
/// no document schema for (the building lane) is not held.
///
/// # Errors
/// Refuses a document that is not JSON or that the schema refuses, naming `key`, the first refusal
/// and where it is; or a lane schema that does not compile.
pub fn hold_lane_document(lane: &str, key: &str, document: &[u8]) -> anyhow::Result<()> {
    let Some(validator) = lane_validators()?.get(lane) else {
        return Ok(());
    };
    let value: serde_json::Value = serde_json::from_slice(document)
        .with_context(|| format!("{lane} {key}: the document is not JSON"))?;
    // The first refusal, as text, before `value` goes: a refusal borrows the value it is about.
    let refused = validator
        .iter_errors(&value)
        .next()
        .map(|error| format!("{error} at {}", error.instance_path()));
    refused.map_or(Ok(()), |why| {
        Err(anyhow::anyhow!(
            "{lane} {key}: the document is not what its schema promises: {why}"
        ))
    })
}

/// Each listed lane's validator, compiled once from the schemas the release compiled in.
fn lane_validators() -> anyhow::Result<&'static BTreeMap<&'static str, jsonschema::Validator>> {
    static COMPILED: OnceLock<Result<BTreeMap<&'static str, jsonschema::Validator>, String>> =
        OnceLock::new();
    COMPILED
        .get_or_init(|| {
            crate::host_document_schemas::LANE_DOCUMENT_SCHEMAS
                .iter()
                .map(|(lane, text)| {
                    let schema: serde_json::Value =
                        serde_json::from_str(text).map_err(|error| {
                            format!("the {lane} lane's schema is not JSON: {error}")
                        })?;
                    let validator = jsonschema::validator_for(&schema).map_err(|error| {
                        format!("the {lane} lane's schema does not compile: {error}")
                    })?;
                    Ok((*lane, validator))
                })
                .collect()
        })
        .as_ref()
        .map_err(|error| anyhow::anyhow!("{error}"))
}

/// What a gateway that reads the major the registry lists for `lane` answers in its
/// capabilities' `document_schemas` (the Worker's `documentSchemas`): the subject's name to its
/// major, empty for a lane the registry does not list.
///
/// # Errors
/// Returns an error when the registry cannot be read.
pub fn document_schemas(
    lane: &str,
) -> anyhow::Result<std::collections::BTreeMap<String, Vec<u32>>> {
    Ok(subject_of_lane(lane)?
        .map(|subject| (subject.subject.clone(), vec![subject.major]))
        .into_iter()
        .collect())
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
    fn the_public_auction_lane_owns_major_one_with_its_legacy_strings() -> anyhow::Result<()> {
        let subject = subject_of_lane("parcel-public-auction")?
            .ok_or_else(|| anyhow::anyhow!("the registry lists the public auction subject"))?;
        let name = "foundation-platform.parcel_public_auction_by_pnu";
        assert_eq!(subject.subject, name);
        assert_eq!(subject.major, 1);
        assert_eq!(
            subject.wire_versions(),
            [format!("{name}.v1"), format!("{name}.v2")]
        );
        // 2026-10-29: v2 was an optional field added to v1, so it is major 1, and its stored
        // documents keep their string as an alias.
        assert!(subject.reads(&format!("{name}.v2")));
        assert!(subject.reads(&format!("{name}.v1")));
        assert!(!subject.reads(&format!("{name}.v3")));
        // 2026-10-29 (root ADR-0340): revision 3 is the first the registry made, so it is written
        // as `<subject>.v1` and its documents carry schema_revision 3; 2026-11-06 (root ADR-0424)
        // revision 4 adds each photo's original, written the same way.
        assert_eq!(subject.current().revision, 4);
        assert_eq!(subject.current().schema_version, format!("{name}.v1"));
        assert_eq!(subject.written_revision(), Some(4));
        // A host lane keeps its own document schema until it moves (root ADR-0336).
        assert!(subject_of_lane("building")?.is_none());
        Ok(())
    }

    #[test]
    fn every_listed_lane_has_its_current_schema_compiled_in() -> anyhow::Result<()> {
        for subject in &registry()?.subjects {
            let (Some(lane), None) = (&subject.owner.lane, &subject.owner.part) else {
                continue;
            };
            let schema: serde_json::Value = serde_json::from_str(
                lane_document_schema(lane)
                    .ok_or_else(|| anyhow::anyhow!("no schema compiled in for {lane}"))?,
            )?;
            let title = schema["title"].as_str().unwrap_or_default();
            assert!(
                title.starts_with(subject.subject.as_str()),
                "{lane}: {title}"
            );
        }
        assert!(lane_document_schema("building").is_none());
        Ok(())
    }

    #[test]
    fn a_document_its_schema_refuses_fails_with_its_key() -> anyhow::Result<()> {
        assert_eq!(
            lane_validators()?.len(),
            crate::host_document_schemas::LANE_DOCUMENT_SCHEMAS.len()
        );
        let refused = hold_lane_document(
            "parcel-public-auction",
            "9999900000000000001",
            br#"{"schema_version":"other"}"#,
        )
        .err()
        .ok_or_else(|| anyhow::anyhow!("a wrong schema_version is refused"))?;
        assert!(
            refused.to_string().contains("9999900000000000001"),
            "{refused}"
        );
        assert!(hold_lane_document("parcel-public-auction", "k", b"not json").is_err());
        // A lane the registry lists no schema for is not held.
        hold_lane_document("building", "k", b"{}")?;
        Ok(())
    }
}
