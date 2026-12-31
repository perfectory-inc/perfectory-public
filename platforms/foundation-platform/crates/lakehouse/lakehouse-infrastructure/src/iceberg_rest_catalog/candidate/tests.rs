//! A candidate's branch, view, publication and removal over metadata the way the catalog serves it.

use serde_json::{json, Value};

type Outcome = Result<(), Box<dyn std::error::Error>>;

use super::super::IcebergTableMetadata;
use super::{
    candidate, onto_candidate, publication, removal, view_candidate, CandidateBranches,
    CandidateCommit,
};

const TABLE: lakehouse_domain::TableName = lakehouse_domain::SILVER_INDUSTRIAL_COMPLEXES.table_name;
const BRANCH: &str = "candidate-run1";
const MAIN: i64 = 11;
const FIRST: i64 = 21;
const SECOND: i64 = 22;

fn snapshot(id: i64, parent: Option<i64>, operation: &str) -> Value {
    let mut snapshot = json!({"snapshot-id": id, "parent-snapshot-id": parent, "timestamp-ms": id * 1000,
           "manifest-list": format!("s3://lake/t/metadata/snap-{id}.avro")});
    snapshot["summary"] =
        json!({"operation": operation, "foundation.ingest-batch-token": format!("token-{id}")});
    snapshot
}

/// `main` at `main` over `extra`, and a candidate of two commits on `MAIN`, whose commit recorded an
/// edition and moved another property the table has.
fn table(main: i64, extra: Option<Value>) -> Result<IcebergTableMetadata, serde_json::Error> {
    let mut snapshots = vec![
        snapshot(MAIN, None, "append"),
        snapshot(FIRST, Some(MAIN), "append"),
        snapshot(SECOND, Some(FIRST), "append"),
    ];
    snapshots.extend(extra);
    serde_json::from_value(json!({
        "table-uuid": "4f7e0bd6-1d0e-4a51-9f39-0b8f5b6c2a10",
        "current-snapshot-id": main,
        "snapshots": snapshots,
        "refs": {"main": {"snapshot-id": main, "type": "branch"},
                 (BRANCH): {"snapshot-id": SECOND, "type": "branch"}},
        "properties": {
            "write.format.default": "parquet",
            "foundation.mark": "of main",
            "candidate-run1/foundation.mark": "of the candidate",
            "candidate-run1/foundation.edition.202612": "21"
        }
    }))
}

/// An append as iceberg-rust builds one for `main` at `head`.
fn append(head: Option<i64>, new: i64) -> (Vec<Value>, Vec<Value>) {
    (
        vec![
            json!({"type": "assert-table-uuid", "uuid": "4f7e0bd6-1d0e-4a51-9f39-0b8f5b6c2a10"}),
            json!({"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": head}),
        ],
        vec![
            json!({"action": "add-snapshot", "snapshot": {"snapshot-id": new}}),
            json!({"action": "set-snapshot-ref", "ref-name": "main", "type": "branch", "snapshot-id": new}),
            json!({"action": "set-properties", "updates": {"foundation.mark": "new"}}),
        ],
    )
}

#[test]
fn a_run_names_the_candidates_it_writes_or_none() -> Outcome {
    let named = CandidateBranches::parse(Some("silver.a=candidate-1, silver.b=candidate-1"))?;
    assert_eq!(named.branch_of("silver.b"), Some("candidate-1"));
    assert_eq!(named.branch_of("silver.c"), None);
    assert_eq!(named.run(), Some("1"));
    let none = CandidateBranches::parse(Some("none"))?;
    assert!(none.is_empty());
    assert_eq!(none.run(), None);
    for bad in [
        "silver.a",
        "silver.a=main",
        "silver.a=candidate-",
        "silver.a=rebuild-1",
    ] {
        assert!(CandidateBranches::parse(Some(bad)).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn the_run_sees_its_candidate_as_main_with_the_properties_its_commits_set() -> Outcome {
    let mut metadata = table(MAIN, None)?;
    view_candidate(&mut metadata, BRANCH);
    assert_eq!(metadata.refs["main"].snapshot_id, SECOND);
    assert_eq!(metadata.current_snapshot_id, json!(SECOND));
    assert_eq!(metadata.properties["foundation.mark"], "of the candidate");
    assert_eq!(metadata.properties["foundation.edition.202612"], "21");

    let mut before = table(MAIN, None)?;
    view_candidate(&mut before, "candidate-run2");
    assert_eq!(before.refs["main"].snapshot_id, MAIN, "no commit yet");
    assert_eq!(before.properties["foundation.mark"], "of main");
    Ok(())
}

#[test]
fn the_first_commit_makes_the_branch_on_mains_head_and_removes_a_dead_runs() -> Outcome {
    let metadata = table(MAIN, None)?;
    let (requirements, updates) = append(Some(MAIN), 31);
    let (requirements, updates) =
        onto_candidate(&metadata, requirements, updates, "candidate-run2")?;
    assert!(
        requirements.contains(
            &json!({"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": MAIN})
        ) && requirements.contains(&json!({"type": "assert-ref-snapshot-id",
            "ref": "candidate-run2", "snapshot-id": null})),
        "{requirements:?}"
    );
    assert_eq!(updates[1]["ref-name"], "candidate-run2");
    assert_eq!(updates[1]["min-snapshots-to-keep"], 100_000);
    assert_eq!(updates[1]["max-ref-age-ms"], 604_800_000);
    assert_eq!(
        updates[2]["updates"],
        json!({"candidate-run2/foundation.mark": "new"}),
        "a property is the table's: it waits under the candidate's name"
    );
    assert_eq!(
        updates[3],
        json!({"action": "remove-snapshot-ref", "ref-name": BRANCH})
    );
    assert_eq!(
        updates[4],
        json!({"action": "remove-properties", "removals":
            ["candidate-run1/foundation.edition.202612", "candidate-run1/foundation.mark"]})
    );
    assert!(
        updates.iter().all(|update| update["ref-name"] != "main"),
        "readers' main is not touched"
    );
    Ok(())
}

#[test]
fn a_table_with_no_snapshot_gets_a_branch_and_no_main() -> Outcome {
    let metadata: IcebergTableMetadata =
        serde_json::from_value(json!({"current-snapshot-id": null, "snapshots": [], "refs": {}}))?;
    let (requirements, updates) = append(None, 31);
    let (requirements, updates) = onto_candidate(&metadata, requirements, updates, BRANCH)?;
    assert_eq!(requirements.len(), 3);
    assert!(updates.iter().all(|update| update["ref-name"] != "main"));
    Ok(())
}

#[test]
fn a_later_commit_moves_the_branch_and_nothing_else() -> Outcome {
    let (requirements, updates) = append(Some(SECOND), 31);
    let (requirements, updates) =
        onto_candidate(&table(MAIN, None)?, requirements, updates, BRANCH)?;
    assert_eq!(
        requirements[1],
        json!({"type": "assert-ref-snapshot-id", "ref": BRANCH, "snapshot-id": SECOND})
    );
    assert_eq!((requirements.len(), updates.len()), (2, 3));
    Ok(())
}

#[test]
fn a_candidate_knows_its_commits_and_the_snapshot_it_was_made_on() -> Outcome {
    let found = candidate(&table(MAIN, None)?, BRANCH)?.ok_or("the candidate")?;
    assert_eq!((found.head, found.base), (SECOND, Some(MAIN)));
    let commit = |id, past| CandidateCommit {
        snapshot_id: id,
        batch: Some(format!("token-{id}")),
        past,
    };
    assert_eq!(
        found.commits,
        vec![commit(SECOND, false), commit(FIRST, false)]
    );
    // One that set an edition under the ones held is told apart: its rows are no current ones.
    let mut between = table(MAIN, None)?;
    for snapshot in &mut between.snapshots {
        if snapshot.snapshot_id == FIRST {
            snapshot.summary.insert(
                lakehouse_domain::PAST_EDITION_PROPERTY.to_owned(),
                json!("synthetic:20990101"),
            );
        }
    }
    let found = candidate(&between, BRANCH)?.ok_or("the candidate")?;
    assert_eq!(
        found.commits,
        vec![commit(SECOND, false), commit(FIRST, true)]
    );
    assert_eq!(candidate(&table(MAIN, None)?, "candidate-run2")?, None);
    Ok(())
}

#[test]
fn publishing_moves_main_and_gives_the_properties_their_names() -> Outcome {
    let (change, published) =
        publication(TABLE, &table(MAIN, None)?, BRANCH)?.ok_or("a publication")?;
    assert_eq!((published.head, published.replaced), (SECOND, Some(MAIN)));
    assert!(
        change.requirements.contains(
            &json!({"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": MAIN})
        ) && change.requirements.contains(
            &json!({"type": "assert-ref-snapshot-id", "ref": BRANCH, "snapshot-id": SECOND})
        )
    );
    assert_eq!(
        change.updates,
        vec![
            json!({"action": "set-snapshot-ref", "ref-name": "main", "type": "branch", "snapshot-id": SECOND}),
            json!({"action": "remove-snapshot-ref", "ref-name": BRANCH}),
            json!({"action": "remove-properties", "removals":
                ["candidate-run1/foundation.edition.202612", "candidate-run1/foundation.mark"]}),
            json!({"action": "set-properties", "updates":
                {"foundation.edition.202612": "21", "foundation.mark": "of the candidate"}}),
        ]
    );
    assert!(publication(TABLE, &table(MAIN, None)?, "candidate-run2")?.is_none());
    Ok(())
}

#[test]
fn a_compaction_of_main_since_is_no_loss_and_a_commit_is() -> Outcome {
    let compacted = table(12, Some(snapshot(12, Some(MAIN), "replace")))?;
    let (change, _) = publication(TABLE, &compacted, BRANCH)?.ok_or("a publication")?;
    assert!(change
        .requirements
        .contains(&json!({"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": 12})));

    let moved = table(12, Some(snapshot(12, Some(MAIN), "append")))?;
    let refused = publication(TABLE, &moved, BRANCH)
        .err()
        .ok_or("a commit the candidate lacks refuses it")?
        .to_string();
    assert!(refused.contains("after the branch started"), "{refused}");
    Ok(())
}

#[test]
fn a_refused_candidate_leaves_with_its_properties() -> Outcome {
    let (requirements, updates) = removal(&table(MAIN, None)?, BRANCH, SECOND);
    assert_eq!(
        requirements,
        vec![json!({"type": "assert-ref-snapshot-id", "ref": BRANCH, "snapshot-id": SECOND})]
    );
    assert_eq!(updates.len(), 2);
    assert!(updates
        .iter()
        .all(|update| update["action"] != "set-properties"));
    Ok(())
}
