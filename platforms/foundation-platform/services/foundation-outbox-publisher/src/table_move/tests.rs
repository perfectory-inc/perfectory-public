use anyhow::Context;
use serde_json::json;

use super::{in_import_order, moves, named, referenced_first};
use crate::bronze_ledger_move::{exported_source, gzip, parse_rows, EXPORT_PREFIX, EXPORT_SUFFIX};

fn group(name: &str) -> anyhow::Result<&'static super::TableMove> {
    named(name)?.with_context(|| format!("no move named {name}"))
}

#[test]
fn every_export_is_named_where_a_source_would_be_and_names_its_group() -> anyhow::Result<()> {
    // The Bronze export's "already exported" set and the import's dispatch both read the name from the key.
    for moved in moves()? {
        let key = format!("{EXPORT_PREFIX}2099-01-01-{}{EXPORT_SUFFIX}", moved.name);
        let name = exported_source(&key).context("a move's key names it")?;
        assert_eq!(
            named(name)?.map(|found| found.name.as_str()),
            Some(moved.name.as_str())
        );
    }
    // A source slug names no group, so its export stays a Bronze ledger export.
    assert!(named("industrylandorkr__industrial_complex_list")?.is_none());
    Ok(())
}

#[test]
fn no_table_moves_in_two_groups_and_no_two_groups_share_a_schema() -> anyhow::Result<()> {
    let tables: Vec<&str> = moves()?
        .iter()
        .flat_map(|moved| moved.table_names())
        .collect();
    let mut unique = tables.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(
        unique.len(),
        tables.len(),
        "a table in two groups: {tables:?}"
    );
    let mut schemas: Vec<&str> = moves()?.iter().map(|moved| moved.schema.as_str()).collect();
    schemas.sort_unstable();
    schemas.dedup();
    assert_eq!(schemas.len(), moves()?.len());
    Ok(())
}

#[test]
fn the_steward_export_is_read_back_and_another_group_s_is_not() -> anyhow::Result<()> {
    let moved = group("lineage-stewardship")?;
    let header = json!({"schema_version": moved.schema, "rows": {
        "lineage_review_item": 1, "lineage_review_claim": 0, "lineage_steward_decision": 1,
        "lineage_steward_approval": 0, "lineage_steward_fold": 0}});
    let lines = [
        header.clone(),
        json!({"table": "lineage_review_item", "row": {"item_id": "i"}}),
        json!({"table": "lineage_steward_decision", "row": {"decision_id": "d", "item_id": "i"}}),
    ];
    let (read, rows) = parse_rows(&gzip(&lines)?, &moved.schema, &moved.table_names())?;
    assert_eq!(read, header);
    assert_eq!(rows.len(), 2);
    // A Bronze export or another group's is not a steward export, and a cut one never imports.
    assert!(parse_rows(
        &gzip(&lines)?,
        "foundation-platform.bronze_ledger_rows.v1",
        &moved.table_names()
    )
    .is_err());
    let complexes = group("industrial-complex")?;
    assert!(parse_rows(&gzip(&lines)?, &complexes.schema, &complexes.table_names()).is_err());
    assert!(parse_rows(&gzip(&lines[..2])?, &moved.schema, &moved.table_names()).is_err());
    Ok(())
}

#[test]
fn a_retired_id_imports_after_the_complex_it_points_at() -> anyhow::Result<()> {
    let moved = group("industrial-complex")?;
    let rows = vec![
        (
            "industrial_complex_retired_id".to_owned(),
            json!({"retired_id": "r", "complex_id": "c"}),
        ),
        ("industrial_complex".to_owned(), json!({"id": "c"})),
    ];
    let ordered: Vec<&str> = in_import_order(moved, rows)?
        .into_iter()
        .map(|(table, _)| table)
        .collect();
    assert_eq!(
        ordered,
        ["industrial_complex", "industrial_complex_retired_id"]
    );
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
    let ordered: Vec<(&str, String)> = in_import_order(group("lineage-stewardship")?, rows)?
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
    assert!(referenced_first(rows, "decision_id", "supersedes_decision_id").is_err());
}

#[test]
fn the_tile_ledger_exports_the_serving_state_and_keeps_the_copied_tables_writable(
) -> anyhow::Result<()> {
    let moved = group("vector-tile-ledger")?;
    // The host keeps its write on the rows the move only copies; it takes it on the rest.
    let kept: Vec<&str> = moved
        .table_names()
        .into_iter()
        .filter(|table| !moved.moved_tables().contains(table))
        .collect();
    assert_eq!(kept, ["source_record", "file_asset"]);
    // Every selection is plain SQL once its sets are written out, and the releases it starts from are the units'.
    for table in moved.table_names() {
        let predicate = moved.predicate(table)?;
        assert!(!predicate.contains('{'), "{table}: {predicate}");
    }
    assert!(moved
        .predicate("vector_tile_release")?
        .contains("SELECT active_release_id FROM catalog.vector_tile_publication_unit"));
    assert_eq!(moved.predicate("vector_tile_publication_unit")?, "true");
    Ok(())
}

#[test]
fn the_tile_ledger_moves_static_releases_and_leaves_an_unmoved_fallback_empty_for_aws(
) -> anyhow::Result<()> {
    let moved = group("vector-tile-ledger")?;
    assert!(moved
        .predicate("vector_tile_release")?
        .contains("WHERE release.source_kind = 'static_pmtiles'"));
    // The unit's row as the export writes it: its fallback emptied when it names a release not moved; every other
    // table's row is the row itself.
    let unit = moved.exported_as("vector_tile_publication_unit")?;
    assert!(unit.starts_with("to_jsonb(t) || CASE WHEN t.fallback_release_id IS NULL OR t.fallback_release_id IN (WITH RECURSIVE"));
    assert!(unit.contains(
        "jsonb_build_object('fallback_release_id', NULL, 'fallback_data_revision', NULL)"
    ));
    assert_eq!(moved.exported_as("vector_tile_release")?, "to_jsonb(t)");
    // The references the moved rows leave empty, which the export refuses to see filled.
    let unused: Vec<(&str, &str)> = moved
        .unused_references
        .iter()
        .flat_map(|(table, references)| {
            references
                .iter()
                .map(move |reference| (table.as_str(), reference.references.as_str()))
        })
        .collect();
    assert_eq!(
        unused,
        [
            (
                "publication_revision",
                "catalog.administrative_boundary_revision"
            ),
            (
                "vector_tile_release",
                "serving_postgis.spatial_projection_load"
            )
        ]
    );
    Ok(())
}

#[test]
fn a_unit_is_written_without_its_releases_first_and_a_release_after_the_one_it_readdresses(
) -> anyhow::Result<()> {
    let moved = group("vector-tile-ledger")?;
    let unit = json!({"id": "u", "unit_key": "zoning", "active_release_id": "r2",
        "active_data_revision": "v", "fallback_release_id": "r1", "fallback_data_revision": "v"});
    let first = moved.first_write("vector_tile_publication_unit", unit.clone());
    assert_eq!(first["unit_key"], "zoning");
    for column in [
        "active_release_id",
        "active_data_revision",
        "fallback_release_id",
        "fallback_data_revision",
    ] {
        assert!(first[column].is_null(), "{column}");
    }
    // Only the unit's release columns wait; a release is written as it was.
    let release = json!({"id": "r2", "readdressed_from_release_id": "r1"});
    assert_eq!(
        moved.first_write("vector_tile_release", release.clone()),
        release
    );
    let rows = vec![
        ("vector_tile_release".to_owned(), release),
        (
            "vector_tile_release".to_owned(),
            json!({"id": "r1", "readdressed_from_release_id": null}),
        ),
        ("vector_tile_publication_unit".to_owned(), unit),
        ("source_record".to_owned(), json!({"id": "s"})),
    ];
    let ordered: Vec<(&str, String)> = in_import_order(moved, rows)?
        .into_iter()
        .map(|(table, row)| (table, row["id"].as_str().unwrap_or_default().to_owned()))
        .collect();
    assert_eq!(
        ordered,
        [
            ("source_record", "s"),
            ("vector_tile_publication_unit", "u"),
            ("vector_tile_release", "r1"),
            ("vector_tile_release", "r2"),
        ]
        .map(|(table, id)| (table, id.to_owned()))
    );
    Ok(())
}
