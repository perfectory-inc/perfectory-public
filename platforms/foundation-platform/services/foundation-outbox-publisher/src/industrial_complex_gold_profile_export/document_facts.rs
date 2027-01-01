//! The facts a complex's notice attachments state, as foundation admits them for its panel.
//!
//! `gold.industrial_complex_document_fact` holds one row per complex per fold run;
//! the newest run is the complex's current row, chosen by the contract's own rule
//! (`LakehouseTableContract::current_rows`), never here. A row whose
//! document admits no kind is the record that the complex's facts left the panel, so it yields no
//! entry here and the profile carries no `document_facts`.

use std::collections::{HashMap, HashSet};

use anyhow::{ensure, Context};
use foundation_shared_kernel::{decode_provider_html_text, Sha256Hex};
use lakehouse_domain::GOLD_COMPLEX_DOCUMENT_FACTS;
use lakehouse_infrastructure::IcebergSnapshotManifestList;
use serde::{Deserialize, Serialize};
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
    /// Per fact kind, what the table's row says of it; what a profile carries once [`for_readers`] shaped it.
    pub(super) kinds: JsonMap<String, JsonValue>,
    /// Excerpts a reader would be given and is not, for the front does not name their files.
    #[serde(skip)]
    pub(super) unnamed_excerpt_count: u64,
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

/// The front's own list of the documents it serves: the first twelve digits of the SHA-256 of each one's name.
#[derive(Deserialize)]
struct Named {
    files: HashSet<String>,
}

const NAMED: &str = include_str!("../../../foundation-by-pnu-gateway/src/documents.json");

/// Leaves null for an excerpt of `kind` the front does not name: a link to it opens nothing.
fn without_unnamed(kind: &mut JsonMap<String, JsonValue>, named: &Named) {
    if let Some(excerpt) = kind.get_mut("excerpt") {
        let is_named = excerpt["sha256"].as_str().is_some_and(|name| {
            named
                .files
                .contains(&Sha256Hex::of(name.as_bytes()).as_str()[..12])
        });
        if !is_named {
            *excerpt = JsonValue::Null;
        }
    }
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
    let named: Named =
        serde_json::from_str(NAMED).context("the front's list of documents it serves")?;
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
        let mut kinds = kinds.clone();
        for kind in kinds.values_mut().filter_map(JsonValue::as_object_mut) {
            without_unnamed(kind, &named);
        }
        facts.insert(
            code,
            DocumentFacts {
                table: table.to_owned(),
                iceberg_snapshot_id: iceberg_snapshot_id.to_owned(),
                run_id: text(row, "run_id")?.to_owned(),
                kinds,
                unnamed_excerpt_count: 0,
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

/// The kinds of a table row (`complex_document_facts_lane.rs`), and the ones a reader is given of them.
const READ_LAND_USE: &str = "land_use_area";
const READ_ZONES: &str = "management_zone_area";
const READ_INDUSTRIES: &str = "industry_page";
const LAND_USE: &str = "land_use";
const ZONES: &str = "management_zones";
const INDUSTRIES: &str = "industries";
/// The register keeps whole m2.
const SAME_M2: f64 = 1.0;
/// The notice's own page at its publisher (산업입지정보시스템), opened without signing in (2026-12-27).
const NOTICE_PAGE: &str = "https://www.industryland.or.kr/il/danref/det/";

/// What a reader is told of a notice: its name, number and date, and its page at its publisher. The
/// attachment itself stays private, so nothing here says which file it is. The publisher's list writes both HTML-escaped.
fn notice(source: &JsonValue) -> JsonValue {
    let read = |field: &str| source[field].as_str().map(decode_provider_html_text);
    json!({
        "notice_number": read("notice_number"),
        "notice_title": read("notice_title"),
        "notice_date": source["notice_date"],
        "url": source["notice_sequence"].as_i64().map(|sequence| format!("{NOTICE_PAGE}{sequence}")),
    })
}

/// The newer notice that may say otherwise, named as the kind's own is, and why it is not the one read.
fn with_newer_unread(mut said: JsonValue, read: &JsonValue) -> JsonValue {
    if let Some(newer) = read.get("newer_unread") {
        said["newer_unread_notice"] = notice(newer);
        said["newer_unread_notice"]["because"] = newer["because"].clone();
    }
    said
}

/// The excerpt's file and which pages of the notice it holds, when the reader could cut one and the front names it.
fn with_excerpt(mut said: JsonValue, read: &JsonValue, unnamed: &mut u64) -> JsonValue {
    match read.get("excerpt") {
        Some(JsonValue::Null) => *unnamed += 1,
        Some(excerpt) => said["excerpt"] = excerpt.clone(),
        None => {}
    }
    said
}

/// `facts` as a profile carries them: every kind named here, and nothing of a row that is not.
pub(super) fn for_readers(facts: DocumentFacts, row: &JsonMap<String, JsonValue>) -> DocumentFacts {
    let mut kinds = JsonMap::new();
    let mut unnamed = 0;
    for (read_as, given_as) in [(READ_LAND_USE, LAND_USE), (READ_ZONES, ZONES)] {
        if let Some(read) = facts.kinds.get(read_as) {
            let said = with_newer_unread(against_register(read, row, &mut unnamed), read);
            kinds.insert(given_as.to_owned(), said);
        }
    }
    if let Some(read) = facts.kinds.get(READ_INDUSTRIES) {
        let said = with_newer_unread(json!({ "notice": notice(&read["source"]) }), read);
        kinds.insert(
            INDUSTRIES.to_owned(),
            with_excerpt(said, read, &mut unnamed),
        );
    }
    DocumentFacts {
        kinds,
        unnamed_excerpt_count: unnamed,
        ..facts
    }
}

/// A table of areas as it stands against the register's own row of the complex, said again at every
/// export, so what a notice was ahead of becomes the ordinary table once the register caught up.
///
/// It is stated only when its total is the register's area (`official`), or when it changes a plan of
/// that very area and its notice is dated after the register's (`newer_than_official`, with both areas
/// and the register's date). Otherwise it is `unread`: the notice is named, no figure is, and no page.
fn against_register(
    read: &JsonValue,
    row: &JsonMap<String, JsonValue>,
    unnamed: &mut u64,
) -> JsonValue {
    let register = row
        .get("official_area_sqm")
        .and_then(JsonValue::as_str)
        .and_then(|area| area.parse::<f64>().ok())
        .zip(register_date(row));
    let is = |found: f64, area: f64| (found - area).abs() <= SAME_M2;
    let replaces = |area: f64| {
        read["replaced_m2"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(JsonValue::as_f64)
            .any(|before| is(before, area))
    };
    let dated_after = |as_of: &str| {
        read["source"]["notice_date"]
            .as_str()
            .is_some_and(|date| date > as_of)
    };
    let mut said = json!({ "notice": notice(&read["source"]), "standing": "unread", "rows": [] });
    match (read["total_m2"].as_f64(), &register) {
        (Some(total), Some((area, _))) if is(total, *area) => said["standing"] = "official".into(),
        (Some(_), Some((area, as_of))) if replaces(*area) && dated_after(as_of) => {
            said["standing"] = "newer_than_official".into();
            said["register"] = json!({ "area_m2": area, "as_of": as_of });
        }
        _ => return said,
    }
    said["plan"] = read["plan"].clone();
    said["total_m2"] = read["total_m2"].clone();
    said["rows"] = read["facts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|fact| fact["value"].clone())
        .collect();
    with_excerpt(said, read, unnamed)
}

/// The first day of the month the register's snapshot is of (`<source>-YYYYMM`): the date its rows
/// were written, as the workbook says itself.
pub(super) fn register_date(row: &JsonMap<String, JsonValue>) -> Option<String> {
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

    use super::{content_row, for_readers, newest_per_complex, DocumentFacts};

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

    /// The kinds a reader is given of a row whose register says `area` as of `snapshot`.
    fn given(kinds: &JsonValue, area: &str, snapshot: &str) -> anyhow::Result<JsonValue> {
        Ok(facts_given(kinds, area, snapshot)?.kinds.into())
    }

    fn facts_given(kinds: &JsonValue, area: &str, snapshot: &str) -> anyhow::Result<DocumentFacts> {
        let held = newest_per_complex(&[row("999990", "20990101T000000Z", kinds)], "t", "7")?;
        let mut catalog = row("999990", "x", &json!({}));
        catalog.insert("official_area_sqm".to_owned(), json!(area));
        catalog.insert("source_snapshot_id".to_owned(), json!(snapshot));
        Ok(for_readers(held["999990"].clone(), &catalog))
    }

    fn read() -> JsonValue {
        let source = json!({
            "notice_sequence": 99001, "notice_number": "n", "notice_title": "t", "notice_date": "2099-06-19",
            "sha256": "a".repeat(64), "media_format": "hwp", "file_title": "f",
        });
        // The entry the front's list keeps for tests.
        let excerpt = json!({"sha256": "8".repeat(64), "first_page": 4, "last_page": 5});
        json!({
            "land_use_area": {
                "source": source, "plan": "land_use_plan", "total_m2": 1100.0, "replaced_m2": [1000.4],
                "facts": [{"value": {"label": "l", "area_m2": 1100.0}, "page_number": 4, "quote": "l 1100.0"}],
                "excerpt": excerpt,
            },
            "industry_page": {"source": source, "excerpt": {"sha256": "8".repeat(64), "first_page": 4, "last_page": 7, "pages": [4, 7]}},
            "sale_price": {"source": source},
        })
    }

    #[test]
    fn a_land_use_table_is_stated_only_as_it_stands_against_the_register() -> anyhow::Result<()> {
        let seen = |area: &str, snapshot: &str| {
            given(&read(), area, snapshot).map(|kinds| kinds["land_use"].clone())
        };
        let newer = seen("1000.00", "vworldkr__industrial_complex_profile-209906")?;
        assert_eq!(newer["standing"], "newer_than_official");
        assert_eq!(
            newer["register"],
            json!({"area_m2": 1000.0, "as_of": "2099-06-01"})
        );
        assert_eq!(newer["rows"], json!([{"label": "l", "area_m2": 1100.0}]));
        assert_eq!(newer["excerpt"]["first_page"], 4);
        // The 구역 are a table beside it, held to the register alike.
        let mut both = read();
        both["management_zone_area"] = both["land_use_area"].clone();
        both["management_zone_area"]["plan"] = json!("management_plan");
        let kinds = given(&both, "1100.00", "p-210001")?;
        assert_eq!(kinds["management_zones"]["plan"], "management_plan");
        assert_eq!(kinds["management_zones"]["standing"], "official");
        assert_eq!(kinds["land_use"]["plan"], "land_use_plan");
        // The register caught up: the ordinary table, by itself.
        let caught_up = seen("1100.00", "vworldkr__industrial_complex_profile-210001")?;
        assert_eq!(caught_up["standing"], "official");
        assert!(caught_up.get("register").is_none());
        // Of a register dated after the notice, of one that does not say its date, or of another area.
        for (area, snapshot) in [
            ("1000.00", "p-209907"),
            ("1000.00", "p"),
            ("900.00", "p-209906"),
        ] {
            let unread = seen(area, snapshot)?;
            assert_eq!(unread["standing"], "unread", "{area} {snapshot}");
            assert_eq!(unread["rows"], json!([]));
            assert_eq!(unread["notice"]["notice_number"], "n");
            assert!(unread.get("total_m2").is_none() && unread.get("excerpt").is_none());
        }
        Ok(())
    }

    #[test]
    fn an_excerpt_the_front_does_not_name_is_left_out_and_counted() -> anyhow::Result<()> {
        let mut read = read();
        read["industry_page"]["excerpt"]["sha256"] = json!("b".repeat(64));
        let given = facts_given(&read, "1100.00", "p-210001")?;
        assert!(given.kinds["industries"].get("excerpt").is_none());
        assert_eq!(given.kinds["industries"]["notice"]["notice_number"], "n");
        assert_eq!(given.kinds["land_use"]["excerpt"]["first_page"], 4);
        assert_eq!(given.unnamed_excerpt_count, 1);
        // A table no reader is given a page of misses none.
        read["land_use_area"]["excerpt"]["sha256"] = json!("b".repeat(64));
        assert_eq!(
            facts_given(&read, "900.00", "p-210001")?.unnamed_excerpt_count,
            1
        );
        assert_eq!(
            facts_given(&read, "1100.00", "p-210001")?.unnamed_excerpt_count,
            2
        );
        Ok(())
    }

    #[test]
    fn a_reader_is_given_the_notice_by_name_and_no_file_of_it() -> anyhow::Result<()> {
        let mut read = read();
        let kinds = given(&read, "1100.00", "p-210001")?;
        assert_eq!(
            kinds["industries"],
            json!({
                "notice": {
                    "notice_number": "n", "notice_title": "t", "notice_date": "2099-06-19",
                    "url": "https://www.industryland.or.kr/il/danref/det/99001",
                },
                "excerpt": {"sha256": "8".repeat(64), "first_page": 4, "last_page": 7, "pages": [4, 7]},
            })
        );
        // Beside the table whether its figures are stated or not.
        for (kind, given_as, because, area) in [
            ("industry_page", "industries", "unread", "1100.00"),
            ("land_use_area", "land_use", "other_area", "1100.00"),
            ("land_use_area", "land_use", "other_area", "900.00"),
        ] {
            read[kind]["newer_unread"] = json!({"notice_sequence": 99002, "notice_number": "m&middot;1", "notice_title": "R&D &middot; t", "because": because});
            assert_eq!(
                given(&read, area, "p-210001")?[given_as]["newer_unread_notice"],
                json!({
                    "notice_number": "m·1", "notice_title": "R&D · t", "notice_date": null,
                    "url": "https://www.industryland.or.kr/il/danref/det/99002", "because": because,
                })
            );
        }
        assert!(kinds.get("sale_price").is_none());
        assert!(!kinds.to_string().contains(&"a".repeat(64)));
        // A page that is not to be shown leaves the notice's name, and the figures read from it.
        for kind in ["land_use_area", "industry_page"] {
            read[kind]
                .as_object_mut()
                .and_then(|kind| kind.remove("excerpt"));
        }
        let kinds = given(&read, "1100.00", "p-210001")?;
        assert_eq!(kinds["land_use"]["total_m2"], 1100.0);
        assert!(kinds["land_use"].get("excerpt").is_none());
        assert!(kinds["industries"].get("excerpt").is_none());
        Ok(())
    }
}
