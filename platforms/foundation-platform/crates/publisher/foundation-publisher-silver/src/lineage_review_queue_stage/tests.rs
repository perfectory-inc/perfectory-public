//! The queue's rules on synthetic rows (PNUs under `99999`), with the vectors Python gives: the item
//! id, a parcel item and what closes one, and a place reference item's bytes and fingerprint.

use duckdb::Connection;

use super::*;
use crate::lineage_steward_read::LineageRow;

const SUBJECT: &str = "9999910100100010000";
const OLD: &str = "9999910100100020000";

fn lineage(predecessor: &str, grade: &str, kind: &str, to: &str) -> LineageRow {
    LineageRow {
        predecessor_pnu: predecessor.to_owned(),
        successor_pnu: SUBJECT.to_owned(),
        relation: "split".to_owned(),
        grade: grade.to_owned(),
        evidence_kind: kind.to_owned(),
        evidence_ref: String::new(),
        from_snapshot_id: "synthetic__parcel-209901".to_owned(),
        to_snapshot_id: to.to_owned(),
        derived_at_utc: Some("00000000000000000001".to_owned()),
    }
}

#[test]
fn an_item_id_is_python_s_uuid5_of_the_unit_and_subject() {
    // str(uuid.uuid5(uuid.NAMESPACE_URL, "lineage-review:parcel:9999910100100010000"))
    assert_eq!(
        item_id("parcel", SUBJECT),
        Uuid::new_v5(
            &Uuid::NAMESPACE_URL,
            b"lineage-review:parcel:9999910100100010000"
        )
    );
    assert_ne!(
        item_id("parcel", SUBJECT),
        item_id("place_reference", SUBJECT)
    );
}

#[test]
fn a_parcel_whose_best_row_is_pending_is_open_with_its_latest_pair() -> anyhow::Result<()> {
    let rows = vec![
        lineage(
            OLD,
            "needs_review",
            "area_match",
            "synthetic__parcel-209903",
        ),
        lineage("", "pending", "none", "synthetic__parcel-209902"),
    ];
    let (items, counts) = parcel_items(&rows)?;
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(
        (item.subject_code.as_str(), item.status),
        (SUBJECT, ReviewStatus::NeedsReview)
    );
    let (_, candidates, etag) = fingerprint(&rows.iter().collect::<Vec<_>>())?;
    assert_eq!(
        (&item.candidates_json, &item.evidence_etag),
        (&candidates, &etag)
    );
    // The latest derived row by (to, from).
    assert_eq!(
        (
            item.from_snapshot_id.as_deref(),
            item.to_snapshot_id.as_deref()
        ),
        (
            Some("synthetic__parcel-209901"),
            Some("synthetic__parcel-209903")
        )
    );
    assert_eq!(counts.get("open_needs_review"), Some(&1));
    Ok(())
}

#[test]
fn stronger_evidence_and_a_standing_decision_close_an_item() -> anyhow::Result<()> {
    // A high-grade link outranks the pending row: closed by evidence.
    let evidence = vec![
        lineage("", "pending", "none", "synthetic__parcel-209902"),
        lineage(OLD, "official", "area_match", "synthetic__parcel-209902"),
    ];
    let (items, counts) = parcel_items(&evidence)?;
    assert!(items.is_empty());
    assert_eq!(counts.get("closed_by_evidence"), Some(&1));

    // A steward's decision on the evidence as it stands closes it; on other evidence it reopens.
    let derived = vec![lineage("", "pending", "none", "synthetic__parcel-209902")];
    let (_, _, etag) = fingerprint(&derived.iter().collect::<Vec<_>>())?;
    let decision = |etag: &str| {
        LineageRow {
        evidence_kind: STEWARD.to_owned(),
        evidence_ref: format!(
            "{{\"evidence_etag\": \"{etag}\", \"decided_at\": \"2099-01-01T00:00:00Z\", \"decision_id\": \"d1\"}}"
        ),
        derived_at_utc: None,
        ..lineage("", "pending", STEWARD, "synthetic__parcel-209902")
    }
    };
    let mut standing = derived.clone();
    standing.push(decision(&etag));
    let (items, counts) = parcel_items(&standing)?;
    assert!(items.is_empty());
    assert_eq!(counts.get("closed_by_steward"), Some(&1));
    let mut lapsed = derived;
    lapsed.push(decision("0000"));
    let (items, counts) = parcel_items(&lapsed)?;
    assert_eq!(items.len(), 1);
    assert_eq!(counts.get("reopened_by_new_evidence"), Some(&1));
    Ok(())
}

#[test]
fn a_place_reference_item_is_python_s_json_and_fingerprint() -> anyhow::Result<()> {
    let groups = vec![
        UnresolvedGroup {
            reason: "jibun_masked".to_owned(),
            legal_dong_code: Some("9999910100".to_owned()),
            rows: 3,
            sample_row_keys: vec!["k3".to_owned(), "k1".to_owned()],
        },
        UnresolvedGroup {
            reason: String::new(),
            legal_dong_code: Some(String::new()),
            rows: 1,
            sample_row_keys: Vec::new(),
        },
    ];
    let items = place_reference_items("silver.synthetic_source", 7, &groups)?;
    assert_eq!(items.len(), 2);
    assert!(items
        .iter()
        .all(|item| item.to_snapshot_id.as_deref() == Some("7")));
    // json.dumps({...}, ensure_ascii=False, sort_keys=True)
    let masked = items
        .iter()
        .find(|item| item.status == ReviewStatus::AwaitingData)
        .context("the masked group")?;
    assert_eq!(
        masked.candidates_json,
        "{\"legal_dong_code\": \"9999910100\", \"reason\": \"jibun_masked\", \"rows\": 3, \
         \"sample_row_keys\": [\"k1\", \"k3\"], \"source\": \"silver.synthetic_source\"}"
    );
    assert_eq!(
        masked.subject_code,
        "silver.synthetic_source|jibun_masked|9999910100"
    );
    assert_eq!(
        masked.evidence_etag,
        evidence_etag(ReviewStatus::AwaitingData, &masked.candidates_json)
    );
    // An empty reason reads as unknown, an empty code as none: a steward's item.
    let unknown = items
        .iter()
        .find(|item| item.status == ReviewStatus::Steward)
        .context("the unknown group")?;
    assert_eq!(unknown.subject_code, "silver.synthetic_source|unknown|-");
    assert_eq!(
        unknown.candidates_json,
        "{\"legal_dong_code\": null, \"reason\": \"unknown\", \"rows\": 1, \"sample_row_keys\": [], \
         \"source\": \"silver.synthetic_source\"}"
    );
    Ok(())
}

#[test]
fn the_review_lineage_is_every_row_of_a_parcel_that_had_a_review_grade() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE silver_parcel_lineage (predecessor_pnu VARCHAR, successor_pnu VARCHAR, \
           relation VARCHAR, grade VARCHAR, evidence_kind VARCHAR, evidence_ref VARCHAR, \
           from_snapshot_id VARCHAR, to_snapshot_id VARCHAR, derived_at_utc TIMESTAMPTZ); \
         INSERT INTO silver_parcel_lineage VALUES \
           ('9999910100100020000', '9999910100100010000', 'split', 'official', 'area_match', NULL, \
            'a', 'b', TIMESTAMPTZ '2099-01-01 00:00:00+00'), \
           (NULL, '9999910100100010000', 'none', 'pending', 'none', NULL, 'a', 'b', \
            TIMESTAMPTZ '2099-01-01 00:00:00+00'), \
           ('9999910100100040000', '9999910100100030000', 'split', 'official', 'area_match', NULL, \
            'a', 'b', TIMESTAMPTZ '2099-01-01 00:00:00+00');",
    )?;
    let rows = load_review_lineage(&connection, &Source::Local)?;
    // The second parcel never had a review-grade row.
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.successor_pnu == SUBJECT));
    assert!(rows.iter().any(|row| row.predecessor_pnu.is_empty()));
    Ok(())
}

#[test]
fn unresolved_rows_group_by_reason_and_code_with_sorted_distinct_samples() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    // silver.registered_factory keeps no versions and has no row key: no sample.
    connection.execute_batch(
        "CREATE TABLE silver_registered_factory (pnu VARCHAR, pnu_unresolved_reason VARCHAR, \
           legal_dong_code VARCHAR); \
         INSERT INTO silver_registered_factory VALUES \
           (NULL, 'no_jibun', '9999910100'), (NULL, 'no_jibun', '9999910100'), \
           (NULL, NULL, NULL), ('9999910100100010000', NULL, '9999910100');",
    )?;
    let groups = load_unresolved(&connection, &Source::Local, "silver.registered_factory")?;
    assert_eq!(
        groups,
        vec![
            UnresolvedGroup {
                reason: "no_jibun".to_owned(),
                legal_dong_code: Some("9999910100".to_owned()),
                rows: 2,
                sample_row_keys: Vec::new(),
            },
            UnresolvedGroup {
                reason: "unknown".to_owned(),
                legal_dong_code: None,
                rows: 1,
                sample_row_keys: Vec::new(),
            },
        ]
    );
    assert!(place_reference_sources().contains(&"silver.registered_factory"));
    Ok(())
}

/// A table that cannot be read gives no list, so its items stay in the steward database; one whose rows
/// all have a lot gives an empty one, which empties them.
#[test]
fn a_table_that_cannot_be_read_gives_no_list_and_one_with_nothing_open_an_empty_one(
) -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    let table = "silver.registered_factory";
    let list = || review_list(&connection, &Source::Local, table, 7, DateTime::UNIX_EPOCH);
    assert!(list().is_err());
    connection.execute_batch(
        "CREATE TABLE silver_registered_factory (pnu VARCHAR, pnu_unresolved_reason VARCHAR, \
           legal_dong_code VARCHAR); \
         INSERT INTO silver_registered_factory VALUES ('9999910100100010000', NULL, '9999910100');",
    )?;
    let (empty, _) = list()?;
    assert_eq!(
        (empty.source.as_deref(), empty.item_count),
        (Some(table), 0)
    );
    connection.execute_batch(
        "INSERT INTO silver_registered_factory VALUES (NULL, 'no_jibun', '9999910100');",
    )?;
    let (open, _) = list()?;
    assert_eq!(
        (open.unit.as_str(), open.items[0].subject_code.as_str()),
        (
            "place_reference",
            "silver.registered_factory|no_jibun|9999910100"
        )
    );
    Ok(())
}

/// Every table the queue reads that has a lane feeds the queue in the pipeline graph. The run reads
/// only the tables its job's edges name and skips the rest, so a source with a lane
/// and no edge would drop out of the queue unseen. A table whose contract carries a `pnu` and its reason
/// before its load runs (`contract_only`, `collected_only`) needs none yet (2026-12-09:
/// `silver.elevator_installation`, `silver.knowledge_industry_center`, `silver.standard_land_price`
/// failed every lineage derive while the queue read them).
#[test]
fn every_source_with_a_lane_feeds_the_queue_in_the_pipeline_graph() -> anyhow::Result<()> {
    let platform = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(platform.join("jobs"))? {
        files.push(entry?.path());
    }
    // A dataset's definition: datasets/<layer>/<name>/dataset.definition.json.
    for layer in std::fs::read_dir(platform.join("datasets"))? {
        for dataset in std::fs::read_dir(layer?.path())? {
            files.push(dataset?.path().join("dataset.definition.json"));
        }
    }
    let mut assets = std::collections::BTreeMap::new();
    let mut feeding = std::collections::BTreeSet::new();
    for path in files {
        if !path.to_string_lossy().ends_with(".definition.json") || !path.is_file() {
            continue;
        }
        let definition: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
        // A table node is named after its table (scripts/catalog/declared_definitions.py table_ids).
        for asset in definition["assets"].as_array().into_iter().flatten() {
            if let Some(id) = asset["id"].as_str() {
                assets.insert(id.to_owned(), asset.clone());
            }
        }
        for edge in definition["dependencies"].as_array().into_iter().flatten() {
            if edge["to"].as_str() == Some("serving-lineage-stewardship") {
                feeding.extend(edge["from"].as_str().map(str::to_owned));
            }
        }
    }
    let without: Vec<&str> = inputs()
        .into_iter()
        .filter(|table| {
            assets
                .get(&table.replace(['.', '_'], "-"))
                .is_some_and(|asset| {
                    !matches!(
                        asset["status"].as_str(),
                        Some("contract_only" | "collected_only")
                    ) && !asset["id"].as_str().is_some_and(|id| feeding.contains(id))
                })
        })
        .collect();
    assert!(
        without.is_empty(),
        "no edge into serving-lineage-stewardship: {without:?}"
    );
    Ok(())
}
