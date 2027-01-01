//! The industrial-complex index: every complex's list fields and the key of its
//! current profile, one document the parcel edge serves as the list and the panel's lookup.
//!
//! The index is what makes the export partial. Each entry records the hash of its complex's Gold
//! row without the run columns; a complex whose hash is the one the current index holds keeps its
//! profile and is not written again, so a Gold rebuild that changed ten complexes writes ten
//! profiles, not every one.

use std::collections::BTreeMap;

use anyhow::Context;
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};
use sha2::{Digest, Sha256};

/// The index's subject in the schema registry: its owner is this block of the connection contract.
const INDEX_SURFACE: &str = "industrial_complex_documents";

/// Gold columns a rebuild writes afresh whatever the row says: left out of the content hash.
const RUN_COLUMNS: [&str; 2] = ["iceberg_snapshot_id", "published_at_utc"];

/// One complex in the index.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(super) struct IndexEntry {
    pub(super) complex_id: String,
    pub(super) official_complex_code: String,
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) status: String,
    /// The source's own words for the kind, the site and the sale: what a list shows.
    #[serde(default)]
    pub(super) kind_raw: Option<String>,
    #[serde(default)]
    pub(super) status_raw: Option<String>,
    #[serde(default)]
    pub(super) lot_sales_status_raw: Option<String>,
    pub(super) development_stage: Option<String>,
    pub(super) sido_code: Option<String>,
    pub(super) sido_name: Option<String>,
    pub(super) sigungu_code: Option<String>,
    pub(super) address_text: Option<String>,
    /// The complex's point, as search gives it; a list written before it had one reads as none.
    #[serde(default)]
    pub(super) lon: Option<f64>,
    #[serde(default)]
    pub(super) lat: Option<f64>,
    pub(super) official_area_sqm: Option<String>,
    #[serde(default)]
    pub(super) lot_sales_status: Option<String>,
    /// ILIS's level in its tree: a list counts level 0 or none, not a complex and its parts twice.
    #[serde(default)]
    pub(super) hierarchy_level: Option<i64>,
    #[serde(default)]
    pub(super) parent_official_complex_code: Option<String>,
    #[serde(default)]
    pub(super) parent_method: Option<String>,
    /// The parts of a complex, of either level ([`name_parts`]); empty for a part and for one without parts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) part_complex_ids: Vec<String>,
    pub(super) profile_object_key: String,
    pub(super) content_sha256: String,
}

/// The Gold snapshot an index generation was read from.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct IndexSource {
    pub(super) table: String,
    pub(super) iceberg_snapshot_id: String,
}

/// The index document.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct IndexDocument {
    pub(super) schema_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) schema_revision: Option<u32>,
    pub(super) generation: u64,
    pub(super) source: IndexSource,
    pub(super) complexes: Vec<IndexEntry>,
}

impl IndexDocument {
    /// The next generation over `complexes` (sorted here), or `None` when they are the entries
    /// `previous` already serves and the index is not made `whole` again: then nothing is written.
    pub(super) fn next(
        previous: Option<&Self>,
        source: IndexSource,
        mut complexes: Vec<IndexEntry>,
        whole: bool,
    ) -> anyhow::Result<Option<Self>> {
        complexes.sort_by(|a, b| a.complex_id.cmp(&b.complex_id));
        name_parts(&mut complexes);
        if !whole && previous.is_some_and(|previous| previous.complexes == complexes) {
            return Ok(None);
        }
        let subject =
            foundation_publisher_core::schema_registry::subject_of_surface(INDEX_SURFACE)?;
        Ok(Some(Self {
            schema_version: format!("{}.v{}", subject.subject, subject.major),
            schema_revision: subject.written_revision(),
            generation: previous.map_or(1, |previous| previous.generation + 1),
            source,
            complexes,
        }))
    }

    /// The exact bytes written and their SHA-256.
    pub(super) fn body(&self) -> anyhow::Result<(Vec<u8>, String)> {
        let mut body =
            serde_json::to_vec(self).context("failed to serialize the industrial-complex index")?;
        body.push(b'\n');
        let sha256 = format!("{:x}", Sha256::digest(&body));
        Ok((body, sha256))
    }
}

/// Gives each complex the ids of its parts ([`parts_of`]).
fn name_parts(complexes: &mut [IndexEntry]) {
    let mut parts = parts_of(complexes.iter().map(|entry| {
        let code = entry.official_complex_code.as_str();
        (code, entry.complex_id.as_str(), entry.hierarchy_level)
    }));
    for complex in complexes {
        if !is_part(complex.hierarchy_level) {
            let parts = parts.remove(&complex.official_complex_code);
            complex.part_complex_ids = parts.unwrap_or_default();
        }
    }
}

/// The ids of the parts among `complexes` (each its code, its id and its level), by the code of the complex they are of.
///
/// A part's code is its complex's five leading characters and one of its own (`126011` and `12601A` of `126010`): of a
/// part's part that names the complex though not the part it is under, so `parent_official_complex_code` is empty there.
pub(super) fn parts_of<'a>(
    complexes: impl Iterator<Item = (&'a str, &'a str, Option<i64>)>,
) -> BTreeMap<String, Vec<String>> {
    let mut parts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (code, id, level) in complexes {
        if let Some((family, _)) = code.split_at_checked(5).filter(|_| is_part(level)) {
            let of = parts.entry(format!("{family}0")).or_default();
            of.push(id.to_owned());
        }
    }
    parts
}

/// Whether one of this level is a part of a complex.
pub(super) fn is_part(level: Option<i64>) -> bool {
    level.is_some_and(|level| level > 0)
}

/// The hash of a Gold row without its run columns. `serde_json`'s map is ordered by key here (no
/// `preserve_order`), so equal rows serialize to equal bytes.
pub(super) fn content_sha256(row: &JsonMap<String, JsonValue>) -> anyhow::Result<String> {
    let mut content = row.clone();
    for column in RUN_COLUMNS {
        content.remove(column);
    }
    let bytes = serde_json::to_vec(&content).context("failed to serialize a Gold row")?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

/// The index entry of one Gold row whose profile is at `profile_object_key`.
pub(super) fn entry(
    row: &JsonMap<String, JsonValue>,
    profile_object_key: String,
    content_sha256: String,
) -> anyhow::Result<IndexEntry> {
    let text = |name: &str| {
        row.get(name)
            .and_then(JsonValue::as_str)
            .map(ToOwned::to_owned)
    };
    let required =
        |name: &str| text(name).with_context(|| format!("Gold catalog row is missing {name}"));
    Ok(IndexEntry {
        complex_id: required("complex_id")?,
        official_complex_code: required("official_complex_code")?,
        name: required("name")?,
        kind: required("kind")?,
        status: required("status")?,
        kind_raw: text("kind_raw"),
        status_raw: text("status_raw"),
        lot_sales_status_raw: text("lot_sales_status_raw"),
        development_stage: text("development_stage"),
        sido_code: text("sido_code"),
        sido_name: text("sido_name"),
        sigungu_code: text("sigungu_code"),
        address_text: text("address_text"),
        lon: row.get("lon").and_then(JsonValue::as_f64),
        lat: row.get("lat").and_then(JsonValue::as_f64),
        official_area_sqm: text("official_area_sqm"),
        lot_sales_status: text("lot_sales_status"),
        hierarchy_level: row.get("hierarchy_level").and_then(JsonValue::as_i64),
        parent_official_complex_code: text("parent_official_complex_code"),
        parent_method: text("parent_method"),
        part_complex_ids: Vec::new(),
        profile_object_key,
        content_sha256,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Map as JsonMap, Value as JsonValue};

    use super::{content_sha256, entry, IndexDocument, IndexSource};

    fn row(name: &str, snapshot: &str) -> JsonMap<String, JsonValue> {
        let JsonValue::Object(map) = json!({
            "complex_id": "0196e7e0-3c20-7000-8000-100000000002",
            "official_complex_code": "999991",
            "name": name,
            "kind": "general",
            "status": "operating",
            "kind_raw": "일반",
            "status_raw": "조성완료",
            "lot_sales_status_raw": "분양중",
            "sido_code": "99",
            "address_text": null,
            "lon": 127.1232,
            "lat": 36.1232,
            "official_area_sqm": "1234.56",
            "lot_sales_status": "in_progress",
            "hierarchy_level": 1,
            "parent_official_complex_code": "999990",
            "parent_method": "inferred_code_scheme",
            "iceberg_snapshot_id": snapshot,
            "published_at_utc": "2026-11-09T00:00:00Z"
        }) else {
            unreachable!("fixture literal is an object")
        };
        map
    }

    fn source() -> IndexSource {
        IndexSource {
            table: "gold.complex_catalog".to_owned(),
            iceberg_snapshot_id: "999990000000000001".to_owned(),
        }
    }

    #[test]
    fn a_rebuild_that_changed_nothing_keeps_the_hash() -> anyhow::Result<()> {
        let first = content_sha256(&row("fixture complex", "999990000000000001"))?;
        assert_eq!(
            first,
            content_sha256(&row("fixture complex", "999990000000000002"))?
        );
        assert_ne!(
            first,
            content_sha256(&row("renamed complex", "999990000000000002"))?
        );
        Ok(())
    }

    #[test]
    fn a_complex_names_its_parts_of_either_level() -> anyhow::Result<()> {
        let one = |id: &str, code: &str, level: Option<i64>| -> anyhow::Result<_> {
            let mut row = row("fixture complex", "999990000000000001");
            row.insert("complex_id".to_owned(), json!(id));
            row.insert("official_complex_code".to_owned(), json!(code));
            row.insert("hierarchy_level".to_owned(), json!(level));
            entry(&row, "serving/k.json".to_owned(), content_sha256(&row)?)
        };
        let index = IndexDocument::next(
            None,
            source(),
            vec![
                one("c0", "999990", Some(0))?,
                one("c1", "999991", Some(1))?,
                one("c2", "99999A", Some(2))?,
                one("d0", "999980", Some(0))?,
                one("e0", "999970", None)?,
                one("e1", "999971", None)?,
            ],
            false,
        )?
        .ok_or_else(|| anyhow::anyhow!("the first index is written"))?;
        let parts: Vec<(&str, String)> = index
            .complexes
            .iter()
            .filter(|entry| !entry.part_complex_ids.is_empty())
            .map(|entry| (entry.complex_id.as_str(), entry.part_complex_ids.join(" ")))
            .collect();
        assert_eq!(
            parts,
            [("c0", "c1 c2".to_owned())],
            "ILIS calls a complex a part by its level alone"
        );
        Ok(())
    }

    #[test]
    fn the_same_entries_write_no_generation_and_a_change_writes_the_next() -> anyhow::Result<()> {
        let key = "serving/industrial_complex/profile/0196e7e0-3c20-7000-8000-100000000003.json";
        let one = |name: &str| -> anyhow::Result<_> {
            let row = row(name, "999990000000000001");
            entry(&row, key.to_owned(), content_sha256(&row)?)
        };
        let first = IndexDocument::next(None, source(), vec![one("fixture complex")?], false)?
            .ok_or_else(|| anyhow::anyhow!("the first index is written"))?;
        assert_eq!(first.generation, 1);
        let part = &first.complexes[0];
        assert_eq!(part.hierarchy_level, Some(1));
        assert_eq!(part.parent_official_complex_code.as_deref(), Some("999990"));
        assert_eq!(part.parent_method.as_deref(), Some("inferred_code_scheme"));
        assert_eq!((part.lon, part.lat), (Some(127.1232), Some(36.1232)));
        assert_eq!(part.lot_sales_status.as_deref(), Some("in_progress"));
        assert_eq!(part.kind_raw.as_deref(), Some("일반"));
        assert_eq!(part.status_raw.as_deref(), Some("조성완료"));
        assert_eq!(part.lot_sales_status_raw.as_deref(), Some("분양중"));
        assert!(
            IndexDocument::next(Some(&first), source(), vec![one("fixture complex")?], false)?
                .is_none()
        );
        let rebuilt =
            IndexDocument::next(Some(&first), source(), vec![one("fixture complex")?], true)?
                .ok_or_else(|| anyhow::anyhow!("a rebuild writes the same entries again"))?;
        assert_eq!(rebuilt.generation, 2);
        let second =
            IndexDocument::next(Some(&first), source(), vec![one("renamed complex")?], false)?
                .ok_or_else(|| anyhow::anyhow!("a changed entry writes a generation"))?;
        assert_eq!(second.generation, 2);
        let (body, _) = second.body()?;
        let parsed: IndexDocument = serde_json::from_slice(&body)?;
        assert_eq!(parsed.complexes, second.complexes);
        Ok(())
    }
}
