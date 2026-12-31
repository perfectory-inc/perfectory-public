//! The by-PNU serving document one parcel publishes to object storage.
//!
//! The document is a pure function of the Gold snapshot it was read from and the row it carries.
//! No wall clock, no run id, no address: a re-export of the same snapshot produces byte-identical
//! packs at the same key, so a create-only collision is an idempotent re-run rather than a
//! conflict.
//!
//! The section payloads reuse the `foundation-contracts` response DTOs the Catalog API serves
//! from Postgres today (`ParcelResponse` minus its Postgres-runtime fields `id`, `version`, and
//! `updated_at`). The baked object and the API response are then the same shape by construction,
//! which is what makes the "same JSON as postgres" proof a field-for-field diff
//! instead of a judgement call.

use std::collections::BTreeMap;

use anyhow::Context;
use foundation_contracts::catalog::{
    ParcelCharacteristicResponse, ParcelForestLedgerResponse, ParcelLandRightResponse,
    ParcelPriceResponse, ParcelTransferEventResponse, ParcelZoningResponse,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};

/// The published document's schema: its subject in the schema registry, compiled in. The
/// other strings of its major stay served beside it until the next whole generation, so a
/// revision costs the documents that change.
pub use foundation_publisher_core::host_document_schemas::{
    PARCEL_DOCUMENT_SCHEMA_EXPANDS, PARCEL_DOCUMENT_SCHEMA_REVISION, PARCEL_DOCUMENT_SCHEMA_VERSION,
};

/// One parcel's document, ready to be packed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParcelServingArtifact {
    /// Parcel the document describes.
    pub pnu: String,
    /// Exact bytes served.
    pub body: Vec<u8>,
}

/// Which Gold snapshot a serving artifact was derived from.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
pub struct GoldSnapshotProvenance {
    /// Lakehouse table the rows were read from.
    pub table: String,
    /// Iceberg snapshot of that table which this artifact represents.
    pub iceberg_snapshot_id: String,
    /// Table metadata document the snapshot was resolved from.
    pub metadata_location: String,
    /// Manifest list every scanned data file was reached through.
    pub manifest_list_location: String,
}

/// Its fields are its subject's current revision in the schema registry: a field
/// gained, lost or renamed is a new revision there.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
pub(crate) struct ParcelByPnuDocument<'a> {
    schema_version: &'static str,
    /// The subject's revision the document was written under; older documents carry none.
    #[serde(skip_serializing_if = "Option::is_none")]
    schema_revision: Option<u32>,
    pnu: &'a str,
    source: &'a GoldSnapshotProvenance,
    /// The 법정동 the PNU's first ten digits are, by the source's own names.
    /// Absent when the newest code list does not hold the code, so such documents stay
    /// byte-identical to before.
    #[serde(skip_serializing_if = "Option::is_none")]
    legal_dong: Option<ParcelLegalDong>,
    /// The 도로명주소 that stand on the parcel, those it is the 대표지번 of first; empty when none does. Absent
    /// from a document built before they were read.
    #[serde(skip_serializing_if = "Option::is_none")]
    road_addresses: Option<Vec<ParcelRoadAddress>>,
    /// Postgres-curated parcel kind. The lakehouse carries no producer for it,
    /// so the Gold projection leaves it null until a merge path is decided; the field stays in
    /// the schema so that decision changes data, not shape.
    kind: Option<String>,
    area_m2: Option<u64>,
    zonings: Vec<ParcelZoningResponse>,
    /// The other lines the 토지이용계획 holds of the parcel, 접함 included, none of `zonings` said
    /// again. Null when that data holds nothing of the parcel: not yet received, never "none apply".
    regulations: Option<Vec<ParcelRegulation>>,
    price: Option<ParcelPriceResponse>,
    characteristics: Option<ParcelCharacteristicResponse>,
    forest_ledger: Option<ParcelForestLedgerResponse>,
    transfer_history: Vec<ParcelTransferEventResponse>,
    land_rights: Vec<ParcelLandRightResponse>,
    land_right_total: u64,
    /// Sections that came from an older PNU through the parcel lineage, keyed by section name:
    /// `lineage:<grade>` (the same land under an older number; a split or merge carries
    /// nothing). Absent when every section is this PNU's own, so documents without a carried
    /// section stay byte-identical to before.
    #[serde(skip_serializing_if = "Option::is_none")]
    attached_via: Option<BTreeMap<String, String>>,
    /// The parcel's lineage edges, both directions: values only, codes as the
    /// lineage table holds them. Absent when it has none, so documents without lineage stay
    /// byte-identical to before.
    #[serde(skip_serializing_if = "Option::is_none")]
    lineage: Option<Vec<ParcelLineageEdge>>,
}

/// One line of `gold.parcel_profile.regulations_json`, in the provider's own words.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
struct ParcelRegulation {
    zone_code: String,
    zone_name: Option<String>,
    /// 1 포함, 2 저촉, 3 접함.
    inclusion_code: String,
    remark: Option<String>,
}

/// One `silver.parcel_lineage` edge as `gold.parcel_profile.lineage_json` carries it.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
struct ParcelLineageEdge {
    /// Null for a `pending` edge: a parcel whose predecessor is not known.
    predecessor_pnu: Option<String>,
    successor_pnu: String,
    /// `code_change`, `jurisdiction_transfer`, `registration_conversion`, `merge`, `split`,
    /// `resurvey` or `other`.
    relation: String,
    cardinality: Option<String>,
    effective_date: Option<String>,
    grade: String,
}

/// `gold.parcel_profile.legal_dong_json`: names only, never the code they stand for.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
struct ParcelLegalDong {
    /// The code's full name (전체 이름) exactly as the code list wrote it.
    name: String,
    /// The lowest unit's own name (최하위 지역명); null when the snapshot carried none.
    lowest_name: Option<String>,
}

/// One line of `gold.parcel_profile.road_addresses_json`.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
struct ParcelRoadAddress {
    road_name: String,
    /// The address is 지하.
    underground: bool,
    building_main_no: u32,
    /// 0 when the address has no 부번.
    building_sub_no: u32,
    /// The parcel is the address's 대표지번, not a further lot (관련지번) of it.
    representative_lot: bool,
}

/// Section names `attached_via` may name — the document's own section fields.
const CARRIED_SECTIONS: [&str; 6] = [
    "zonings",
    "price",
    "characteristics",
    "forest_ledger",
    "transfer_history",
    "land_rights",
];

/// Builds the serving artifact for one `gold.parcel_profile` row.
///
/// # Errors
/// Returns an error when a required column is absent or a section column does not parse as the
/// contract DTO it must carry; the message names the offending column.
pub fn build(
    provenance: &GoldSnapshotProvenance,
    row: &JsonMap<String, JsonValue>,
) -> anyhow::Result<ParcelServingArtifact> {
    let pnu = row
        .get("pnu")
        .and_then(JsonValue::as_str)
        .context("gold.parcel_profile row is missing pnu")?;

    let document = ParcelByPnuDocument {
        schema_version: PARCEL_DOCUMENT_SCHEMA_VERSION,
        schema_revision: PARCEL_DOCUMENT_SCHEMA_REVISION,
        pnu,
        source: provenance,
        legal_dong: optional_section(row, "legal_dong_json")?,
        road_addresses: optional_section(row, "road_addresses_json")?,
        kind: optional_string(row, "kind")?,
        area_m2: optional_u64(row, "area_m2")?,
        zonings: required_section(row, "zonings_json")?,
        regulations: optional_section(row, "regulations_json")?,
        price: optional_section(row, "price_json")?,
        characteristics: optional_section(row, "characteristics_json")?,
        forest_ledger: optional_section(row, "forest_ledger_json")?,
        transfer_history: required_section(row, "transfer_history_json")?,
        land_rights: required_section(row, "land_rights_json")?,
        land_right_total: required_u64(row, "land_right_total")?,
        attached_via: attached_via(row)?,
        lineage: optional_section(row, "lineage_json")?,
    };

    let mut body = serde_json::to_vec_pretty(&document)
        .context("failed to serialize the parcel by-PNU serving document")?;
    body.push(b'\n');

    Ok(ParcelServingArtifact {
        pnu: pnu.to_owned(),
        body,
    })
}

/// Parses a required JSON-string section column into its contract DTO shape.
fn required_section<T: DeserializeOwned>(
    row: &JsonMap<String, JsonValue>,
    column: &str,
) -> anyhow::Result<T> {
    let raw = row
        .get(column)
        .and_then(JsonValue::as_str)
        .with_context(|| format!("gold.parcel_profile row is missing {column}"))?;
    serde_json::from_str(raw).with_context(|| {
        format!("gold.parcel_profile column {column} does not parse as its contract shape")
    })
}

/// Parses an optional JSON-string section column; a null or absent column is an absent section.
fn optional_section<T: DeserializeOwned>(
    row: &JsonMap<String, JsonValue>,
    column: &str,
) -> anyhow::Result<Option<T>> {
    match row.get(column) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(raw)) => serde_json::from_str(raw).map(Some).with_context(|| {
            format!("gold.parcel_profile column {column} does not parse as its contract shape")
        }),
        Some(other) => anyhow::bail!(
            "gold.parcel_profile column {column} must be a JSON string or null, got {other}"
        ),
    }
}

/// Parses `attached_via_json`: a JSON object from section name to its lineage path.
fn attached_via(
    row: &JsonMap<String, JsonValue>,
) -> anyhow::Result<Option<BTreeMap<String, String>>> {
    const COLUMN: &str = "attached_via_json";
    let Some(paths) = optional_section::<BTreeMap<String, String>>(row, COLUMN)? else {
        return Ok(None);
    };
    for (section, path) in &paths {
        anyhow::ensure!(
            CARRIED_SECTIONS.contains(&section.as_str()),
            "gold.parcel_profile column {COLUMN} names an unknown section {section}"
        );
        anyhow::ensure!(
            path.starts_with("lineage:"),
            "gold.parcel_profile column {COLUMN} gives {section} an unknown path {path}"
        );
    }
    Ok((!paths.is_empty()).then_some(paths))
}

fn optional_string(
    row: &JsonMap<String, JsonValue>,
    column: &str,
) -> anyhow::Result<Option<String>> {
    match row.get(column) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(value)) => Ok(Some(value.clone())),
        Some(other) => {
            anyhow::bail!(
                "gold.parcel_profile column {column} must be a string or null, got {other}"
            )
        }
    }
}

fn optional_u64(row: &JsonMap<String, JsonValue>, column: &str) -> anyhow::Result<Option<u64>> {
    match row.get(column) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(value) => value.as_u64().map(Some).with_context(|| {
            format!("gold.parcel_profile column {column} must be a non-negative integer")
        }),
    }
}

fn required_u64(row: &JsonMap<String, JsonValue>, column: &str) -> anyhow::Result<u64> {
    row.get(column)
        .with_context(|| format!("gold.parcel_profile row is missing {column}"))?
        .as_u64()
        .with_context(|| {
            format!("gold.parcel_profile column {column} must be a non-negative integer")
        })
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Map as JsonMap, Value as JsonValue};

    use super::{build, GoldSnapshotProvenance, PARCEL_DOCUMENT_SCHEMA_VERSION};

    // Snapshot ids and PNUs sit in the repository-reserved synthetic namespaces
    // (`tools/semgrep/rules/public-repository-safety.yml`): a real Iceberg snapshot id is a 19-digit
    // integer and is indistinguishable by shape from a parcel number.
    fn provenance() -> GoldSnapshotProvenance {
        GoldSnapshotProvenance {
            table: "gold.parcel_profile".to_owned(),
            iceberg_snapshot_id: "999990000000000001".to_owned(),
            metadata_location: "s3://lakehouse/metadata/00001.metadata.json".to_owned(),
            manifest_list_location: "s3://lakehouse/metadata/snap-1.avro".to_owned(),
        }
    }

    fn row() -> JsonMap<String, JsonValue> {
        let JsonValue::Object(map) = json!({
            "pnu": "9999900000100000000",
            "area_m2": 331,
            "zonings_json": "[{\"zone_code\":\"UQA320\",\"zone_name\":\"synthetic zone\",\"anchor_code\":\"UQA320\",\"inclusion_code\":\"1\"}]",
            "price_json": "{\"price_per_m2\":123000,\"base_year\":2026,\"base_month\":1,\"announced_date\":\"2026-01-01\"}",
            "characteristics_json": null,
            "forest_ledger_json": null,
            "transfer_history_json": "[]",
            "land_rights_json": "[]",
            "land_right_total": 0,
            "source_snapshot_id": "999990000000000002"
        }) else {
            unreachable!("fixture literal is an object");
        };
        map
    }

    #[test]
    fn a_price_carries_the_years_its_row_holds() -> anyhow::Result<()> {
        let mut row = row();
        let years =
            json!([{"base_year": 2099, "price_per_m2": 2}, {"base_year": 2098, "price_per_m2": 1}]);
        let price = json!({"price_per_m2": 2, "base_year": 2099, "base_month": 1, "announced_date": null,
                           "history": years});
        row.insert("price_json".to_owned(), json!(price.to_string()));
        let document: JsonValue = serde_json::from_slice(&build(&provenance(), &row)?.body)?;
        assert_eq!(document["price"]["history"], years);
        Ok(())
    }

    #[test]
    fn builds_a_deterministic_document_from_snapshot_and_row() -> anyhow::Result<()> {
        let first = build(&provenance(), &row())?;
        let second = build(&provenance(), &row())?;

        assert_eq!(first, second, "the document must be a pure function");
        assert_eq!(first.pnu, "9999900000100000000");

        let document: JsonValue = serde_json::from_slice(&first.body)?;
        assert_eq!(document["schema_version"], PARCEL_DOCUMENT_SCHEMA_VERSION);
        assert_eq!(document["pnu"], "9999900000100000000");
        assert_eq!(document["source"]["table"], "gold.parcel_profile");
        assert_eq!(document["kind"], JsonValue::Null);
        assert_eq!(document["area_m2"], 331);
        assert_eq!(document["zonings"][0]["zone_code"], "UQA320");
        assert_eq!(document["price"]["price_per_m2"], 123_000);
        assert!(
            document["price"].get("history").is_none(),
            "a row built before the years were kept says nothing of them"
        );
        assert_eq!(document["characteristics"], JsonValue::Null);
        assert_eq!(document["forest_ledger"], JsonValue::Null);
        assert_eq!(document["transfer_history"], json!([]));
        assert_eq!(document["land_rights"], json!([]));
        assert_eq!(document["land_right_total"], 0);
        assert!(
            document.get("attached_via").is_none(),
            "a row with nothing carried must not grow a field"
        );
        assert!(first.body.ends_with(b"\n"));
        Ok(())
    }

    #[test]
    fn a_carried_section_names_its_lineage_path() -> anyhow::Result<()> {
        let mut carried = row();
        carried.insert(
            "attached_via_json".to_owned(),
            JsonValue::String("{\"price\":\"lineage:code_derived\"}".to_owned()),
        );
        let document: JsonValue = serde_json::from_slice(&build(&provenance(), &carried)?.body)?;
        assert_eq!(
            document["attached_via"],
            json!({"price": "lineage:code_derived"})
        );

        let mut plain = row();
        plain.insert("attached_via_json".to_owned(), JsonValue::Null);
        assert_eq!(
            build(&provenance(), &plain)?,
            build(&provenance(), &row())?,
            "a null path column is the same document as no column"
        );
        Ok(())
    }

    /// No 토지이용계획 of the parcel, one that names nothing beyond its 용도지역, and one that does.
    #[test]
    fn a_parcel_without_a_plan_is_not_one_nothing_applies_to() -> anyhow::Result<()> {
        let said = |held: JsonValue| -> anyhow::Result<JsonValue> {
            let mut row = row();
            row.insert("regulations_json".to_owned(), held);
            let document: JsonValue = serde_json::from_slice(&build(&provenance(), &row)?.body)?;
            Ok(document["regulations"].clone())
        };
        assert_eq!(said(JsonValue::Null)?, JsonValue::Null);
        assert_eq!(said(json!("[]"))?, json!([]));
        let line = json!([{"zone_code": "UMZ100", "zone_name": "합성구역", "inclusion_code": "3",
                           "remark": null}]);
        assert_eq!(said(json!(line.to_string()))?, line);
        Ok(())
    }

    /// A parcel no 도로명주소 stands on says so; a row built before they were read says nothing.
    #[test]
    fn a_parcel_names_the_road_addresses_on_it() -> anyhow::Result<()> {
        let said = |held: JsonValue| -> anyhow::Result<Option<JsonValue>> {
            let mut row = row();
            row.insert("road_addresses_json".to_owned(), held);
            let document: JsonValue = serde_json::from_slice(&build(&provenance(), &row)?.body)?;
            Ok(document.get("road_addresses").cloned())
        };
        assert_eq!(said(JsonValue::Null)?, None);
        assert_eq!(said(json!("[]"))?, Some(json!([])));
        let line = json!([{"road_name": "가상로", "underground": false, "building_main_no": 12,
                           "building_sub_no": 0, "representative_lot": true}]);
        assert_eq!(said(json!(line.to_string()))?, Some(line));
        assert!(said(json!("[{\"road_name\": \"가상로\"}]")).is_err());
        Ok(())
    }

    #[test]
    fn lineage_edges_are_values_and_absent_without_lineage() -> anyhow::Result<()> {
        let mut linked = row();
        linked.insert(
            "lineage_json".to_owned(),
            JsonValue::String(
                "[{\"predecessor_pnu\":\"9999900000100000000\",\"successor_pnu\":\"9999900000100010000\",\"relation\":\"split\",\"cardinality\":\"1:N\",\"effective_date\":\"2099-08-02\",\"grade\":\"official\"},{\"successor_pnu\":\"9999900000100000000\",\"relation\":\"other\",\"grade\":\"pending\"}]"
                    .to_owned(),
            ),
        );
        let document: JsonValue = serde_json::from_slice(&build(&provenance(), &linked)?.body)?;
        assert_eq!(document["lineage"][0]["relation"], "split");
        assert_eq!(
            document["lineage"][0]["successor_pnu"],
            "9999900000100010000"
        );
        assert_eq!(document["lineage"][1]["predecessor_pnu"], JsonValue::Null);
        assert_eq!(document["lineage"][1]["grade"], "pending");

        let document: JsonValue = serde_json::from_slice(&build(&provenance(), &row())?.body)?;
        assert!(
            document.get("lineage").is_none(),
            "a row without lineage must not grow a field"
        );
        let mut null = row();
        null.insert("lineage_json".to_owned(), JsonValue::Null);
        assert_eq!(build(&provenance(), &null)?, build(&provenance(), &row())?);

        // Display text or evidence beyond the edge's values is refused, not passed through.
        let mut extra = row();
        extra.insert(
            "lineage_json".to_owned(),
            JsonValue::String(
                "[{\"successor_pnu\":\"9999900000100000000\",\"relation\":\"split\",\"grade\":\"official\",\"label\":\"x\"}]"
                    .to_owned(),
            ),
        );
        let error = build(&provenance(), &extra).expect_err("an unknown edge field must refuse");
        assert!(error.to_string().contains("lineage_json"), "{error}");
        Ok(())
    }

    #[test]
    fn the_legal_dong_and_the_forest_ownership_are_named_as_the_source_wrote_them(
    ) -> anyhow::Result<()> {
        let mut named = row();
        named.insert(
            "legal_dong_json".to_owned(),
            JsonValue::String(
                "{\"name\":\"synthetic-si synthetic-dong\",\"lowest_name\":\"synthetic-dong\"}"
                    .to_owned(),
            ),
        );
        named.insert(
            "forest_ledger_json".to_owned(),
            JsonValue::String(
                "{\"land_category\":\"synthetic\",\"area_m2\":30.0,\"ownership_kind\":\"01\",\"ownership_kind_name\":\"synthetic-owner-kind\",\"co_owner_count\":1}"
                    .to_owned(),
            ),
        );
        let document: JsonValue = serde_json::from_slice(&build(&provenance(), &named)?.body)?;
        assert_eq!(
            document["legal_dong"],
            json!({"name": "synthetic-si synthetic-dong", "lowest_name": "synthetic-dong"})
        );
        assert_eq!(document["forest_ledger"]["ownership_kind"], "01");
        assert_eq!(
            document["forest_ledger"]["ownership_kind_name"],
            "synthetic-owner-kind"
        );

        // A file-sourced snapshot has no lowest name: it stays null, nothing is derived.
        let mut unlowest = row();
        unlowest.insert(
            "legal_dong_json".to_owned(),
            JsonValue::String(
                "{\"name\":\"synthetic-si synthetic-dong\",\"lowest_name\":null}".to_owned(),
            ),
        );
        let document: JsonValue = serde_json::from_slice(&build(&provenance(), &unlowest)?.body)?;
        assert_eq!(document["legal_dong"]["lowest_name"], JsonValue::Null);

        // No name, no field: such documents keep their bytes.
        let document: JsonValue = serde_json::from_slice(&build(&provenance(), &row())?.body)?;
        assert!(document.get("legal_dong").is_none());
        let mut null = row();
        null.insert("legal_dong_json".to_owned(), JsonValue::Null);
        assert_eq!(build(&provenance(), &null)?, build(&provenance(), &row())?);

        // The code a name stands for is not passed through beside it.
        let mut coded = row();
        coded.insert(
            "legal_dong_json".to_owned(),
            JsonValue::String(
                "{\"name\":\"synthetic-dong\",\"lowest_name\":null,\"code\":\"9999900000\"}"
                    .to_owned(),
            ),
        );
        let error = build(&provenance(), &coded).expect_err("a code beside the name must refuse");
        assert!(error.to_string().contains("legal_dong_json"), "{error}");
        Ok(())
    }

    #[test]
    fn refuses_a_path_for_an_unknown_section_or_of_an_unknown_kind() {
        for bad in [
            "{\"owner\":\"lineage:official\"}",
            "{\"price\":\"polygon_overlap\"}",
            "{\"price\":\"origin:split:official\"}",
        ] {
            let mut row = row();
            row.insert(
                "attached_via_json".to_owned(),
                JsonValue::String(bad.to_owned()),
            );
            let error = build(&provenance(), &row).expect_err("an unknown path must refuse");
            assert!(error.to_string().contains("attached_via_json"), "{error}");
        }
    }

    #[test]
    fn refuses_a_row_missing_its_identity_or_required_sections() {
        let mut no_pnu = row();
        no_pnu.remove("pnu");
        let error = build(&provenance(), &no_pnu).expect_err("missing pnu must refuse");
        assert!(error.to_string().contains("pnu"), "{error}");

        let mut no_zonings = row();
        no_zonings.remove("zonings_json");
        let error = build(&provenance(), &no_zonings).expect_err("missing zonings must refuse");
        assert!(error.to_string().contains("zonings_json"), "{error}");
    }

    #[test]
    fn refuses_a_section_that_does_not_parse_as_its_contract_shape() {
        let mut bad_price = row();
        bad_price.insert(
            "price_json".to_owned(),
            JsonValue::String("{\"price_per_m2\":\"not-a-number\"}".to_owned()),
        );
        let error = build(&provenance(), &bad_price).expect_err("malformed price must refuse");
        assert!(error.to_string().contains("price_json"), "{error}");

        let mut wrong_type = row();
        wrong_type.insert(
            "transfer_history_json".to_owned(),
            json!({"not": "a string"}),
        );
        let error = build(&provenance(), &wrong_type).expect_err("non-string section must refuse");
        assert!(
            error.to_string().contains("transfer_history_json"),
            "{error}"
        );
    }
}
