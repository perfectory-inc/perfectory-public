use serde_json::json;

use super::{in_import_order, superseded_first, table_names, EXPORT_NAME, SCHEMA};
use crate::bronze_ledger_move::{exported_source, gzip, parse_rows, EXPORT_PREFIX, EXPORT_SUFFIX};

#[test]
fn the_steward_export_is_named_where_a_source_would_be_and_is_read_back() -> anyhow::Result<()> {
    // The Bronze export's "already exported" set and the import's dispatch both read the name from the key.
    let key = format!("{EXPORT_PREFIX}2099-01-01-{EXPORT_NAME}{EXPORT_SUFFIX}");
    assert_eq!(exported_source(&key), Some(EXPORT_NAME));
    let header = json!({"schema_version": SCHEMA, "rows": {
        "lineage_review_item": 1, "lineage_review_claim": 0, "lineage_steward_decision": 1,
        "lineage_steward_approval": 0, "lineage_steward_fold": 0}});
    let lines = [
        header.clone(),
        json!({"table": "lineage_review_item", "row": {"item_id": "i"}}),
        json!({"table": "lineage_steward_decision", "row": {"decision_id": "d", "item_id": "i"}}),
    ];
    let (read, rows) = parse_rows(&gzip(&lines)?, SCHEMA, &table_names())?;
    assert_eq!(read, header);
    assert_eq!(rows.len(), 2);
    // A Bronze export is not a steward export, and a cut one never imports.
    assert!(parse_rows(
        &gzip(&lines)?,
        "foundation-platform.bronze_ledger_rows.v1",
        &table_names()
    )
    .is_err());
    assert!(parse_rows(&gzip(&lines[..2])?, SCHEMA, &table_names()).is_err());
    Ok(())
}

#[test]
fn rows_import_table_by_table_and_a_decision_after_the_one_it_supersedes() -> anyhow::Result<()> {
    let rows = vec![
        (
            "lineage_steward_fold".to_owned(),
            json!({"decision_id": "d1"}),
        ),
        (
            "lineage_steward_decision".to_owned(),
            json!({"decision_id": "d3", "supersedes_decision_id": "d2"}),
        ),
        (
            "lineage_steward_decision".to_owned(),
            json!({"decision_id": "d2", "supersedes_decision_id": "d1"}),
        ),
        (
            "lineage_steward_decision".to_owned(),
            json!({"decision_id": "d1", "supersedes_decision_id": null}),
        ),
        ("lineage_review_item".to_owned(), json!({"item_id": "i"})),
    ];
    let ordered: Vec<(&str, String)> = in_import_order(rows)?
        .into_iter()
        .map(|(table, row)| {
            let id = row["decision_id"]
                .as_str()
                .or(row["item_id"].as_str())
                .unwrap_or_default();
            (table, id.to_owned())
        })
        .collect();
    assert_eq!(
        ordered,
        [
            ("lineage_review_item", "i"),
            ("lineage_steward_decision", "d1"),
            ("lineage_steward_decision", "d2"),
            ("lineage_steward_decision", "d3"),
            ("lineage_steward_fold", "d1"),
        ]
        .map(|(table, id)| (table, id.to_owned()))
    );
    Ok(())
}

#[test]
fn a_decision_superseding_one_the_export_lacks_is_refused() {
    let rows = vec![json!({"decision_id": "d2", "supersedes_decision_id": "gone"})];
    assert!(superseded_first(rows).is_err());
}
