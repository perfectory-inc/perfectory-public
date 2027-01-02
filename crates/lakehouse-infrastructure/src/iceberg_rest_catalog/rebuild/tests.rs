//! The rebuild's branch view, start and publication over metadata the way the catalog serves it.

use serde_json::{json, Value};

type Outcome = Result<(), Box<dyn std::error::Error>>;

use lakehouse_domain::ChangedSource;

use super::super::{
    data_head, lineage, main_history, summaries, IcebergRestCatalog, IcebergTableMetadata,
};
use super::{
    onto_branch, publication, stale_copies, start_body, started, view_branch, RebuildBranches,
    RebuildStart, REBUILD_BRANCH_KEEPS,
};

const OLD: i64 = 11;
const COMPACTED: i64 = 12;
const MARK: i64 = 21;
const RELOADED: i64 = 22;
const LOADED: i64 = 23;

fn snapshot(id: i64, parent: Option<i64>, summary: Value) -> Value {
    let mut snapshot = json!({"snapshot-id": id, "parent-snapshot-id": parent, "timestamp-ms": id * 1000,
           "manifest-list": format!("s3://lake/t/metadata/snap-{id}.avro")});
    snapshot["summary"] = summary;
    snapshot
}

/// `main` at `OLD` (an edition 202610 load, its batch record and edition copied) and the rebuild's
/// branch: its mark on `OLD`, then 202610 again (`RELOADED`) and 202611 (`LOADED`, 7 rows).
fn table(main_extra: Option<Value>) -> Result<IcebergTableMetadata, serde_json::Error> {
    let mut snapshots = vec![
        snapshot(
            OLD,
            None,
            json!({"operation": "append", "total-records": "5",
            "foundation.ingest-batch-token": "old-token", "foundation.ingest-batch-objects": "bronze/old",
            "foundation.edition": "202610"}),
        ),
        snapshot(
            MARK,
            Some(OLD),
            json!({"operation": "delete", "perfectory.rebuild": "r1",
            "total-records": "0"}),
        ),
        snapshot(
            RELOADED,
            Some(MARK),
            json!({"operation": "append", "total-records": "3",
            "foundation.ingest-batch-token": "reload-token", "foundation.ingest-batch-objects": "bronze/old",
            "foundation.edition": "202610"}),
        ),
        snapshot(
            LOADED,
            Some(RELOADED),
            json!({"operation": "append", "total-records": "7",
            "foundation.ingest-batch-token": "new-token", "foundation.ingest-batch-objects": "bronze/new",
            "foundation.edition": "202611"}),
        ),
    ];
    let mut main = OLD;
    if let Some(extra) = main_extra {
        main = extra["snapshot-id"].as_i64().unwrap_or_default();
        snapshots.push(extra);
    }
    serde_json::from_value(json!({
        "table-uuid": "4f7e0bd6-1d0e-4a51-9f39-0b8f5b6c2a10",
        "current-snapshot-id": main,
        "snapshots": snapshots,
        "refs": {"main": {"snapshot-id": main, "type": "branch"},
                 "rebuild-r1": {"snapshot-id": LOADED, "type": "branch"}},
        "properties": {
            "perfectory.rebuild": "r1",
            "foundation.ingest-batch-objects.old-token": "bronze/old",
            "foundation.ingest-batch-objects.11": "bronze/old",
            "foundation.ingest-batch-objects.new-token": "bronze/new",
            "foundation.edition.202610": OLD.to_string(),
            "write.format.default": "parquet"
        }
    }))
}

#[test]
fn a_run_names_the_rebuilds_it_writes_or_none() -> Outcome {
    let named = RebuildBranches::parse(Some("silver.a=rebuild-x, silver.b=rebuild-2026-12-12-y"))?;
    assert_eq!(named.branch_of("silver.a"), Some("rebuild-x"));
    assert_eq!(named.branch_of("silver.b"), Some("rebuild-2026-12-12-y"));
    assert_eq!(named.branch_of("silver.c"), None);
    assert!(RebuildBranches::parse(Some("none"))?.is_empty());
    assert!(RebuildBranches::parse(None)?.is_empty());
    for bad in [
        "silver.a",
        "silver.a=main",
        "silver.a=rebuild-",
        "a=rebuild-x",
    ] {
        assert!(RebuildBranches::parse(Some(bad)).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn the_rebuilding_lane_sees_the_branch_as_main_and_none_of_the_old_records() -> Outcome {
    let mut metadata = table(None)?;
    view_branch(&mut metadata, "rebuild-r1");
    assert_eq!(metadata.refs["main"].snapshot_id, LOADED);
    assert_eq!(metadata.current_snapshot_id, json!(LOADED));
    let walked: Vec<i64> = lineage(&metadata, Some(LOADED))
        .map(|snapshot| snapshot.snapshot_id)
        .collect();
    assert_eq!(
        walked,
        vec![LOADED, RELOADED, MARK],
        "the past starts at the rebuild's mark"
    );
    let mut kept: Vec<&str> = metadata.properties.keys().map(String::as_str).collect();
    kept.sort_unstable();
    assert_eq!(
        kept,
        vec![
            "foundation.ingest-batch-objects.new-token",
            "perfectory.rebuild",
            "write.format.default"
        ],
        "the old load's copies (by token and by snapshot) and its edition are not the rebuilt table's"
    );
    Ok(())
}

#[test]
fn a_table_whose_branch_is_gone_is_seen_as_stored() -> Outcome {
    let mut metadata = table(None)?;
    view_branch(&mut metadata, "rebuild-other");
    assert_eq!(metadata.refs["main"].snapshot_id, OLD);
    assert_eq!(metadata.properties.len(), 6);
    assert!(
        stale_copies(&metadata, OLD).is_empty(),
        "main's lineage has no mark"
    );
    Ok(())
}

#[test]
fn the_committers_commit_for_main_is_made_a_commit_of_the_branch() {
    let (requirements, updates) = onto_branch(
        vec![
            json!({"type": "assert-table-uuid", "uuid": "4f7e0bd6-1d0e-4a51-9f39-0b8f5b6c2a10"}),
            json!({"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": LOADED}),
        ],
        vec![
            json!({"action": "add-snapshot", "snapshot": {"snapshot-id": 23}}),
            json!({"action": "set-snapshot-ref", "ref-name": "main", "type": "branch", "snapshot-id": 23}),
            json!({"action": "set-properties", "updates": {"k": "v"}}),
        ],
        "rebuild-r1",
    );
    assert_eq!(requirements[0]["type"], "assert-table-uuid");
    assert_eq!(requirements[1]["ref"], "rebuild-r1");
    assert_eq!(updates[0]["action"], "add-snapshot");
    assert_eq!(updates[1]["ref-name"], "rebuild-r1");
    assert_eq!(updates[1]["min-snapshots-to-keep"], REBUILD_BRANCH_KEEPS);
    assert_eq!(
        updates[2],
        json!({"action": "set-properties", "updates": {"k": "v"}})
    );
}

#[test]
fn a_rebuild_starts_on_mains_head_with_an_empty_marked_snapshot() {
    let body = start_body(
        "r1",
        &RebuildStart {
            snapshot_id: MARK,
            parent_snapshot_id: OLD,
            sequence_number: 9,
            timestamp_ms: 1_000,
            manifest_list: "s3://lake/t/metadata/snap-21.avro".to_owned(),
            schema_id: 0,
        },
    );
    assert_eq!(
        body["requirements"],
        json!([
            {"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": OLD},
            {"type": "assert-ref-snapshot-id", "ref": "rebuild-r1", "snapshot-id": null}
        ])
    );
    let added = &body["updates"][0]["snapshot"];
    assert_eq!(added["parent-snapshot-id"], OLD);
    assert_eq!(added["summary"]["operation"], "delete");
    assert_eq!(added["summary"]["perfectory.rebuild"], "r1");
    assert_eq!(added["summary"]["total-records"], "0");
    assert_eq!(body["updates"][1]["ref-name"], "rebuild-r1");
    assert_eq!(body["updates"][2]["updates"]["perfectory.rebuild"], "r1");
}

#[test]
fn an_audited_branch_is_published_as_main_in_one_commit() -> Outcome {
    let metadata = table(None)?;
    let publication = publication(
        lakehouse_domain::TableName::fixture("silver.t"),
        &metadata,
        "rebuild-r1",
    )?
    .ok_or("a branch")?;
    assert_eq!(publication.published.head, LOADED);
    assert_eq!(publication.published.replaced, Some(OLD));
    assert_eq!(publication.published.records, 7);
    assert_eq!(
        publication.body["requirements"],
        json!([
            {"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": OLD},
            {"type": "assert-ref-snapshot-id", "ref": "rebuild-r1", "snapshot-id": LOADED}
        ])
    );
    let updates = publication.body["updates"].as_array().ok_or("updates")?;
    assert_eq!(
        updates[0],
        json!({"action": "set-snapshot-ref", "ref-name": "main", "type": "branch", "snapshot-id": LOADED})
    );
    assert_eq!(
        updates[1],
        json!({"action": "remove-snapshot-ref", "ref-name": "rebuild-r1"})
    );
    assert_eq!(
        updates[2],
        json!({"action": "remove-properties", "removals": [
            "foundation.ingest-batch-objects.11",
            "foundation.ingest-batch-objects.old-token"
        ]})
    );
    assert_eq!(
        updates[3],
        json!({"action": "set-properties", "updates": {
            "foundation.edition.202610": RELOADED.to_string(),
            "foundation.edition.202611": LOADED.to_string()
        }}),
        "main's copy of 202610 named the old load: it names the reload now"
    );
    assert_eq!(publication.published.editions, 2);
    assert_eq!(publication.published.removed_copies, 2);
    Ok(())
}

#[test]
fn readers_wait_for_the_branch_and_go_on_with_its_rows_once_it_is_published() -> Outcome {
    let mut metadata = table(None)?;
    assert_eq!(started(&metadata), Some("rebuild-r1"));
    let publication = publication(
        lakehouse_domain::TableName::fixture("silver.t"),
        &metadata,
        "rebuild-r1",
    )?
    .ok_or("a branch")?;
    // The refs as the catalog holds them after that one commit.
    for update in publication.body["updates"].as_array().ok_or("updates")? {
        let name = update["ref-name"].as_str().unwrap_or_default().to_owned();
        if update["action"] == "set-snapshot-ref" {
            metadata
                .refs
                .insert(name, serde_json::from_value(update.clone())?);
        } else if update["action"] == "remove-snapshot-ref" {
            metadata.refs.remove(&name);
        }
    }
    assert_eq!(started(&metadata), None);
    assert_eq!(
        data_head(&main_history(&metadata)).map(|head| head.snapshot_id),
        Some(LOADED)
    );
    // What was built from the old rows still finds the commits they are of, which `main` no longer comes from.
    let past = |at| -> Vec<i64> {
        summaries(&metadata, Some(at))
            .iter()
            .map(|commit| commit.snapshot_id)
            .collect()
    };
    assert_eq!(past(OLD), [OLD]);
    assert!(!main_history(&metadata)
        .iter()
        .any(|commit| commit.snapshot_id == OLD));
    assert!(past(99).is_empty(), "expired");
    Ok(())
}

#[test]
fn a_branch_that_lost_an_edition_main_holds_is_not_published() -> Outcome {
    let mut metadata = table(None)?;
    // main held 202609, which the branch did not load again.
    metadata.properties.remove("foundation.edition.202610");
    metadata
        .properties
        .insert("foundation.edition.202609".to_owned(), OLD.to_string());
    metadata
        .snapshots
        .iter_mut()
        .filter(|snapshot| snapshot.snapshot_id == OLD)
        .for_each(|old| {
            old.summary
                .insert("foundation.edition".to_owned(), json!("202609"));
        });
    let refused = publication(
        lakehouse_domain::TableName::fixture("silver.t"),
        &metadata,
        "rebuild-r1",
    )
    .err()
    .ok_or("an edition lost")?;
    assert!(refused.to_string().contains("202609"), "{refused}");
    Ok(())
}

/// `table`, its editions `main`'s, the reloaded and the loaded one, as the lanes name them.
fn editions_named(
    main: &str,
    reloaded: &str,
    loaded: &str,
) -> Result<IcebergTableMetadata, serde_json::Error> {
    let mut metadata = table(None)?;
    metadata.properties.remove("foundation.edition.202610");
    metadata
        .properties
        .insert(format!("foundation.edition.{main}"), OLD.to_string());
    for (id, edition) in [(OLD, main), (RELOADED, reloaded), (LOADED, loaded)] {
        metadata
            .snapshots
            .iter_mut()
            .filter(|snapshot| snapshot.snapshot_id == id)
            .for_each(|snapshot| {
                snapshot
                    .summary
                    .insert("foundation.edition".to_owned(), json!(edition));
            });
    }
    Ok(metadata)
}

#[test]
fn editions_of_a_source_the_contract_says_was_replaced_are_not_lost() -> Outcome {
    let juso = lakehouse_domain::SILVER_JUSO_ROAD_ADDRESS.table_name;
    let changed = ChangedSource::of(juso).ok_or("its source changed")?;
    let (from, to) = (changed.from, changed.to);
    let old = format!("{from}:20991031");
    let next = [format!("{to}:20991130"), format!("{to}:20991231")];
    let published = publication(
        juso,
        &editions_named(&old, &next[0], &next[1])?,
        "rebuild-r1",
    )?
    .ok_or("a branch")?;
    assert_eq!(published.published.editions, 2);
    assert!(
        published.body["updates"][2]["removals"]
            .as_array()
            .is_some_and(|gone| gone.contains(&json!(format!("foundation.edition.{old}")))),
        "main names no edition it no longer holds"
    );
    let refused = |table, metadata: &IcebergTableMetadata| {
        publication(table, metadata, "rebuild-r1")
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default()
    };
    // Another table, an edition of the source it reads now, and a branch without that source.
    let other = lakehouse_domain::TableName::fixture("silver.t");
    assert!(refused(other, &editions_named(&old, &next[0], &next[1])?).contains(&old));
    let lost = format!("{to}:20991029");
    assert!(refused(juso, &editions_named(&lost, &next[0], &next[1])?).contains(&lost));
    assert!(refused(juso, &editions_named(&old, "x:1", "x:2")?).contains(&old));
    Ok(())
}

#[test]
fn main_may_have_been_compacted_but_not_appended_to_since_the_start() -> Outcome {
    let compacted = table(Some(snapshot(
        COMPACTED,
        Some(OLD),
        json!({"operation": "replace", "total-records": "5"}),
    )))?;
    assert!(publication(
        lakehouse_domain::TableName::fixture("silver.t"),
        &compacted,
        "rebuild-r1"
    )?
    .is_some());
    let appended = table(Some(snapshot(
        COMPACTED,
        Some(OLD),
        json!({"operation": "append", "total-records": "6"}),
    )))?;
    let refused = publication(
        lakehouse_domain::TableName::fixture("silver.t"),
        &appended,
        "rebuild-r1",
    )
    .err()
    .ok_or("main took rows")?;
    assert!(
        refused.to_string().contains("after the branch started"),
        "{refused}"
    );
    Ok(())
}

#[test]
fn an_empty_branch_is_never_published_and_a_missing_one_is_nothing_to_do() -> Outcome {
    let mut metadata = table(None)?;
    if let Some(loaded) = metadata
        .snapshots
        .iter_mut()
        .find(|snapshot| snapshot.snapshot_id == LOADED)
    {
        loaded
            .summary
            .insert("total-records".to_owned(), json!("0"));
    }
    let refused = publication(
        lakehouse_domain::TableName::fixture("silver.t"),
        &metadata,
        "rebuild-r1",
    )
    .err()
    .ok_or("no row")?;
    assert!(refused.to_string().contains("holds no row"), "{refused}");
    assert!(publication(
        lakehouse_domain::TableName::fixture("silver.t"),
        &table(None)?,
        "rebuild-gone"
    )?
    .is_none());
    Ok(())
}

/// The rows a publication counts are the ones a reader of the snapshot gets.
#[test]
fn a_snapshot_holds_the_rows_its_reader_gets() -> Outcome {
    let metadata: IcebergTableMetadata = serde_json::from_value(json!({
        "table-uuid": "4f7e0bd6-1d0e-4a51-9f39-0b8f5b6c2a10",
        "snapshots": [
            snapshot(1, None, json!({"operation": "overwrite", "total-records": "100", "total-position-deletes": "0"})),
            // A merge replaces five rows: the old ones are deleted by position and still counted.
            snapshot(2, Some(1), json!({"operation": "overwrite", "added-records": "5", "added-position-deletes": "5",
                                        "total-records": "105", "total-position-deletes": "5"})),
            // A compaction drops two of them with their file and keeps the deletes, which now point at no live file.
            snapshot(3, Some(2), json!({"operation": "replace", "deleted-records": "5", "added-records": "3",
                                        "total-records": "103", "total-position-deletes": "5"})),
            snapshot(4, Some(3), json!({"operation": "append", "total-records": "103", "total-position-deletes": "5"})),
            snapshot(5, Some(4), json!({"operation": "overwrite", "added-records": "1", "removed-position-deletes": "1",
                                        "added-position-deletes": "2", "total-records": "104",
                                        "total-position-deletes": "6"})),
            // A table of row versions says its current rows itself, and a compaction after it changes none.
            snapshot(6, None, json!({"operation": "append", "total-records": "107", "foundation.version-seq": "2",
                                     "foundation.current-records": "99"})),
            snapshot(7, Some(6), json!({"operation": "replace", "total-records": "107"})),
            snapshot(8, None, json!({"operation": "overwrite", "total-records": "10", "total-equality-deletes": "2"})),
            snapshot(9, None, json!({"operation": "overwrite"}))
        ]
    }))?;
    let count = |id| {
        IcebergRestCatalog::record_count_at(
            lakehouse_domain::TableName::fixture("silver.t"),
            &metadata,
            id,
        )
    };
    for (id, rows) in [(1, 100), (2, 100), (3, 100), (4, 100), (6, 99), (7, 99)] {
        assert_eq!(count(id)?, rows, "snapshot {id}");
    }
    for (id, why) in [
        (5, "dangle"),
        (8, "equality deletes"),
        (9, "no total-records"),
        (10, "no longer holds"),
    ] {
        let refused = count(id).err().ok_or(why)?;
        assert!(
            refused.to_string().contains(why),
            "snapshot {id}: {refused}"
        );
    }
    Ok(())
}
