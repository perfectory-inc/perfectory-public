//! Relationship evidence the Gold serving boundary checks.
use std::sync::LazyLock;

use anyhow::ensure;
use regex::Regex;
use serde::{Deserialize, Serialize};

/// Shared relationship policy read by the Spark Gold writer and this serving boundary.
const BUILDING_UNIT_HANDOFF_CONTRACT: &str =
    include_str!("../../../../contracts/lakehouse/building-unit-handoff.json");

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BuildingLinkEvidence {
    pub unit_row_id: Option<String>,
    building_link_method: Option<String>,
    building_link_source_record_id: Option<String>,
    building_link_input_sha256: Option<String>,
    building_link_reason: Option<String>,
    /// Always null: the staff correction that filled it is gone, Gold's column is not.
    normalization_application_id: Option<String>,
}

#[derive(Deserialize)]
struct PolicyWire {
    source_method: String,
    sha256_pattern: String,
}

struct Policy {
    source_method: String,
    sha256: Regex,
}

static POLICY: LazyLock<Result<Policy, String>> = LazyLock::new(|| {
    fn load() -> anyhow::Result<Policy> {
        #[derive(Deserialize)]
        struct Contract {
            relationship_evidence_policy: PolicyWire,
        }
        let wire = serde_json::from_str::<Contract>(BUILDING_UNIT_HANDOFF_CONTRACT)?
            .relationship_evidence_policy;
        Ok(Policy {
            source_method: wire.source_method,
            sha256: Regex::new(&wire.sha256_pattern)?,
        })
    }
    load().map_err(|error| format!("invalid building relationship evidence contract: {error:#}"))
});

fn text(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

impl BuildingLinkEvidence {
    /// A unit's own key is canonical and is not its parent, and a present relation carries the
    /// source evidence it was read from.
    pub fn validate(
        &self,
        unit_register_pk: &str,
        building_pk: Option<&str>,
    ) -> anyhow::Result<()> {
        ensure!(
            !unit_register_pk.is_empty() && unit_register_pk.trim() == unit_register_pk,
            "unit register PK must be a nonempty canonical key"
        );
        ensure!(
            building_pk != Some(unit_register_pk),
            "unit cannot be its own parent"
        );
        ensure!(
            text(&self.normalization_application_id).is_none(),
            "a building link cites a staff correction, which nothing records"
        );
        let Some(building_pk) = building_pk else {
            return Ok(());
        };
        ensure!(
            !building_pk.is_empty() && building_pk.trim() == building_pk,
            "building_register_pk must be a nonempty canonical key"
        );
        let policy = POLICY
            .as_ref()
            .map_err(|error| anyhow::anyhow!(error.clone()))?;
        ensure!(
            text(&self.unit_row_id).is_some()
                && text(&self.building_link_method) == Some(policy.source_method.as_str())
                && text(&self.building_link_source_record_id).is_some()
                && text(&self.building_link_input_sha256)
                    .is_some_and(|digest| policy.sha256.is_match(digest))
                && text(&self.building_link_reason).is_none(),
            "building relationship lacks verified source evidence"
        );
        Ok(())
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn source_fixture() -> serde_json::Value {
    serde_json::json!({"unit_row_id":"source-row:UNIT-1", "building_link_method":"parent_key",
        "building_link_source_record_id":"bronze/basis.txt#line=1", "building_link_input_sha256":"a".repeat(64)})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn self_parent_and_noncanonical_unit_keys_are_refused() -> anyhow::Result<()> {
        let evidence: BuildingLinkEvidence = serde_json::from_value(source_fixture())?;
        assert!(evidence.validate("UNIT-1", Some("UNIT-1")).is_err());
        for unit in ["", " UNIT-1", "UNIT-1 "] {
            assert!(evidence.validate(unit, Some("BLDG-1")).is_err());
        }
        Ok(())
    }

    #[test]
    fn a_link_needs_complete_source_evidence() -> anyhow::Result<()> {
        let source = json!({"unit_row_id":"source-row:UNIT-1", "building_link_method":"parent_key",
            "building_link_source_record_id":"bronze/basis.txt#line=1", "building_link_input_sha256":"a".repeat(64)});
        let parse = |value| serde_json::from_value::<BuildingLinkEvidence>(value);
        parse(source.clone())?.validate("UNIT-1", Some("BLDG-1"))?;
        for (field, value) in [
            ("building_link_method", json!("canonical_dong")),
            ("building_link_source_record_id", json!(" ")),
            ("building_link_input_sha256", json!("invalid")),
            ("building_link_reason", json!("conflicting_parent")),
            (
                "normalization_application_id",
                json!("11111111-1111-4111-8111-111111111111"),
            ),
        ] {
            let mut invalid = source.clone();
            invalid[field] = value;
            assert!(
                parse(invalid)?.validate("UNIT-1", Some("BLDG-1")).is_err(),
                "{field}"
            );
        }
        assert!(parse(json!({}))?
            .validate("UNIT-1", Some("BLDG-1"))
            .is_err());
        parse(json!({}))?.validate("UNIT-1", None)?;
        Ok(())
    }
    #[test]
    fn evidence_round_trip_preserves_all_fields_and_refuses_unknown_claims() -> anyhow::Result<()> {
        let source = source_fixture();
        let evidence: BuildingLinkEvidence = serde_json::from_value(source.clone())?;
        let encoded = serde_json::to_value(&evidence)?;
        assert_eq!(encoded["unit_row_id"], source["unit_row_id"]);
        assert_eq!(
            encoded["building_link_source_record_id"],
            source["building_link_source_record_id"]
        );
        assert_eq!(
            encoded["building_link_input_sha256"],
            source["building_link_input_sha256"]
        );
        assert!(encoded
            .get("building_link_reason")
            .is_some_and(serde_json::Value::is_null));
        assert!(encoded
            .get("normalization_application_id")
            .is_some_and(serde_json::Value::is_null));
        assert_eq!(
            evidence,
            serde_json::from_value::<BuildingLinkEvidence>(encoded)?
        );
        let mut unknown = source;
        unknown["alternate_parent"] = serde_json::json!("BLDG-2");
        assert!(serde_json::from_value::<BuildingLinkEvidence>(unknown).is_err());
        Ok(())
    }
}
