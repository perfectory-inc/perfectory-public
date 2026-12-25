//! The facts a complex's notice attachments state, as foundation admits them for its panel.
//!
//! `gold.industrial_complex_document_fact` holds one row per complex per fold run;
//! the newest run is the complex's current row, chosen by the contract's own rule
//! (`LakehouseTableContract::current_rows`), never here. A row whose
//! document admits no kind is the record that the complex's facts left the panel, so it yields no
//! entry here and the profile carries no `document_facts`.

use std::collections::HashMap;

use anyhow::{ensure, Context};
use lakehouse_domain::GOLD_COMPLEX_DOCUMENT_FACTS;
use lakehouse_infrastructure::IcebergSnapshotManifestList;
use serde::Serialize;
use serde_json::{json, Map as JsonMap, Value as JsonValue};

use foundation_publisher_silver::duckdb_parquet_stage::rows_at;

/// One complex's admitted facts, as the profile carries them under `document_facts`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(super) struct DocumentFacts {
    /// Lakehouse table the facts were read from.
    pub(super) table: String,
    /// Iceberg snapshot of that table which was read.
    pub(super) iceberg_snapshot_id: String,
    /// Fold run whose row this is: part of the profile's identity, since the facts change apart
    /// from the catalog row.
    pub(super) run_id: String,
    /// Per fact kind, its source notice attachment and its facts with their pages.
    pub(super) kinds: JsonMap<String, JsonValue>,
}

/// The current facts of every complex that has any, keyed by `official_complex_code`.
pub(super) fn current(
    snapshot: &IcebergSnapshotManifestList,
) -> anyhow::Result<HashMap<String, DocumentFacts>> {
    let rows = rows_at(
        &GOLD_COMPLEX_DOCUMENT_FACTS,
        lakehouse_infrastructure::SnapshotPin::head(snapshot.snapshot_id),
    )?;
    newest_per_complex(
        &rows,
        snapshot.table_name.as_str(),
        &snapshot.snapshot_id.to_string(),
    )
}

/// The newest row per complex, decoded; complexes whose newest row admits no kind are left out.
pub(super) fn newest_per_complex(
    rows: &[JsonMap<String, JsonValue>],
    table: &str,
    iceberg_snapshot_id: &str,
) -> anyhow::Result<HashMap<String, DocumentFacts>> {
    for row in rows {
        text(row, "official_complex_code")?;
        text(row, "run_id")?;
    }
    // Two rows of one complex from one run tie, and the rule refuses them.
    let current = GOLD_COMPLEX_DOCUMENT_FACTS.current_rows(rows)?;
    let mut facts = HashMap::with_capacity(current.len());
    for row in current {
        let code = text(row, "official_complex_code")?.to_owned();
        let document: JsonValue = serde_json::from_str(text(row, "document_facts_json")?)
            .with_context(|| {
                format!("{table}: complex {code}'s document_facts_json is not JSON")
            })?;
        let kinds = document
            .get("kinds")
            .and_then(JsonValue::as_object)
            .with_context(|| format!("{table}: complex {code}'s document has no kinds object"))?;
        ensure!(
            kinds.values().all(JsonValue::is_object),
            "{table}: complex {code}'s kinds are not objects"
        );
        if kinds.is_empty() {
            continue;
        }
        facts.insert(
            code,
            DocumentFacts {
                table: table.to_owned(),
                iceberg_snapshot_id: iceberg_snapshot_id.to_owned(),
                run_id: text(row, "run_id")?.to_owned(),
                kinds: kinds.clone(),
            },
        );
    }
    Ok(facts)
}

/// The row as its content is compared with the served index: the catalog row plus the facts'
/// kinds (not their run or snapshot, so a refold that states the same facts writes nothing).
pub(super) fn content_row(
    row: &JsonMap<String, JsonValue>,
    facts: Option<&DocumentFacts>,
) -> JsonMap<String, JsonValue> {
    let mut content = row.clone();
    if let Some(facts) = facts {
        content.insert(
            "document_facts".to_owned(),
            JsonValue::Object(facts.kinds.clone()),
        );
    }
    content
}

/// The kind whose table is held to the official register's area.
const LAND_USE: &str = "land_use_area";
/// The register keeps whole m2.
const SAME_M2: f64 = 1.0;

/// `facts` as they stand against the register's own row of the complex, said again at every export,
/// so what a notice was ahead of becomes the ordinary table once the register caught up.
///
/// A land use table is stated only when its total is the register's area (`official`), or when it
/// changes a plan of that very area and its notice is dated after the register's
/// (`newer_than_official`, with both areas and the register's date). Otherwise it is `unread`: the
/// notice is named and no figure is.
pub(super) fn against_register(
    mut facts: DocumentFacts,
    row: &JsonMap<String, JsonValue>,
) -> DocumentFacts {
    let Some(land_use) = facts
        .kinds
        .get_mut(LAND_USE)
        .and_then(JsonValue::as_object_mut)
    else {
        return facts;
    };
    let register = row
        .get("official_area_sqm")
        .and_then(JsonValue::as_str)
        .and_then(|area| area.parse::<f64>().ok())
        .zip(register_date(row));
    let replaced = land_use.remove("replaced_m2");
    let total = land_use.get("total_m2").and_then(JsonValue::as_f64);
    let is = |found: f64, area: f64| (found - area).abs() <= SAME_M2;
    let standing = match (total, &register) {
        (Some(total), Some((area, _))) if is(total, *area) => "official",
        (Some(_), Some((area, as_of)))
            if replaced
                .iter()
                .filter_map(JsonValue::as_array)
                .flatten()
                .filter_map(JsonValue::as_f64)
                .any(|before| is(before, *area))
                && land_use["source"]["notice_date"]
                    .as_str()
                    .is_some_and(|date| date > as_of.as_str()) =>
        {
            land_use.insert(
                "register".to_owned(),
                json!({ "area_m2": area, "as_of": as_of }),
            );
            "newer_than_official"
        }
        _ => {
            land_use.remove("total_m2");
            land_use.insert("facts".to_owned(), json!([]));
            "unread"
        }
    };
    land_use.insert("standing".to_owned(), json!(standing));
    facts
}

/// The first day of the month the register's snapshot is of (`<source>-YYYYMM`): the date its rows
/// were written, as the workbook says itself.
fn register_date(row: &JsonMap<String, JsonValue>) -> Option<String> {
    let month = row
        .get("source_snapshot_id")?
        .as_str()?
        .rsplit('-')
        .next()?;
    (month.len() == 6 && month.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| format!("{}-{}-01", &month[..4], &month[4..]))
}

fn text<'a>(row: &'a JsonMap<String, JsonValue>, name: &str) -> anyhow::Result<&'a str> {
    row.get(name)
        .and_then(JsonValue::as_str)
        .with_context(|| format!("gold.industrial_complex_document_fact row is missing {name}"))
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Map as JsonMap, Value as JsonValue};

    use super::{against_register, content_row, newest_per_complex};

    fn row(code: &str, run_id: &str, kinds: &JsonValue) -> JsonMap<String, JsonValue> {
        let JsonValue::Object(row) = json!({
            "official_complex_code": code,
            "document_facts_json": json!({"schema": "complex-document-facts.v1", "kinds": kinds}).to_string(),
            "fact_count": 1,
            "run_id": run_id,
        }) else {
            unreachable!()
        };
        row
    }

    #[test]
    fn the_newest_run_of_each_complex_is_its_facts() -> anyhow::Result<()> {
        let old = json!({"land_use_area": {"facts": [1]}});
        let new = json!({"land_use_area": {"facts": [2]}});
        let rows = [
            row("999990", "20991231T000000Z", &new),
            row("999990", "20990101T000000Z", &old),
        ];
        let facts = newest_per_complex(&rows, "gold.industrial_complex_document_fact", "7")?;
        let held = &facts["999990"];
        assert_eq!(held.run_id, "20991231T000000Z");
        assert_eq!(held.kinds["land_use_area"]["facts"], json!([2]));
        assert_eq!(held.iceberg_snapshot_id, "7");
        Ok(())
    }

    #[test]
    fn a_complex_whose_newest_row_admits_nothing_has_no_facts() -> anyhow::Result<()> {
        let rows = [
            row(
                "999990",
                "20990101T000000Z",
                &json!({"land_use_area": {"facts": [1]}}),
            ),
            row("999990", "20991231T000000Z", &json!({})),
        ];
        assert!(newest_per_complex(&rows, "t", "7")?.is_empty());
        Ok(())
    }

    #[test]
    fn two_rows_of_one_run_are_refused() {
        let kinds = json!({"land_use_area": {}});
        let rows = [
            row("999990", "20990101T000000Z", &kinds),
            row("999990", "20990101T000000Z", &kinds),
        ];
        assert!(newest_per_complex(&rows, "t", "7").is_err());
    }

    #[test]
    fn the_content_changes_with_the_kinds_and_not_with_the_run() -> anyhow::Result<()> {
        let catalog = row("999990", "x", &json!({}));
        let kinds = json!({"land_use_area": {"facts": [1]}});
        let first = newest_per_complex(&[row("999990", "20990101T000000Z", &kinds)], "t", "7")?;
        let refold = newest_per_complex(&[row("999990", "20991231T000000Z", &kinds)], "t", "8")?;
        assert_eq!(
            content_row(&catalog, first.get("999990")),
            content_row(&catalog, refold.get("999990"))
        );
        assert_ne!(
            content_row(&catalog, first.get("999990")),
            content_row(&catalog, None)
        );
        Ok(())
    }

    #[test]
    fn a_land_use_table_is_stated_only_as_it_stands_against_the_register() -> anyhow::Result<()> {
        let kinds = json!({"land_use_area": {
            "source": {"notice_date": "2099-06-19"}, "total_m2": 1100.0, "replaced_m2": [1000.4],
            "facts": [1],
        }});
        let held = newest_per_complex(&[row("999990", "20990101T000000Z", &kinds)], "t", "7")?;
        let seen = |area: &str, snapshot: &str| {
            let mut catalog = row("999990", "x", &json!({}));
            catalog.insert("official_area_sqm".to_owned(), json!(area));
            catalog.insert("source_snapshot_id".to_owned(), json!(snapshot));
            against_register(held["999990"].clone(), &catalog).kinds["land_use_area"].clone()
        };
        let newer = seen("1000.00", "vworldkr__industrial_complex_profile-209906");
        assert_eq!(newer["standing"], "newer_than_official");
        assert_eq!(
            newer["register"],
            json!({"area_m2": 1000.0, "as_of": "2099-06-01"})
        );
        assert_eq!(newer["facts"], json!([1]));
        // The register caught up: the ordinary table, by itself.
        let caught_up = seen("1100.00", "vworldkr__industrial_complex_profile-210001");
        assert_eq!(caught_up["standing"], "official");
        assert!(caught_up.get("register").is_none());
        // Of a register dated after the notice, of one that does not say its date, or of another area.
        for (area, snapshot) in [
            ("1000.00", "p-209907"),
            ("1000.00", "p"),
            ("900.00", "p-209906"),
        ] {
            let unread = seen(area, snapshot);
            assert_eq!(unread["standing"], "unread", "{area} {snapshot}");
            assert_eq!(unread["facts"], json!([]));
            assert!(unread.get("total_m2").is_none() && unread.get("replaced_m2").is_none());
        }
        Ok(())
    }
}
