//! The closed list of `dataset.yaml`. That a folder builds the rows of the stage it replaces is that
//! stage's test (`record_kind_stage/tests.rs`), but for the land folder's, which are here: a part of a stage is
//! not the stage's own test.

use duckdb::Connection;

use super::{parcel_land, DatasetStage};
use crate::{
    kind_versions_stage::{changed_for_test, read_for_test, KindVersionsStage},
    parcel_panel_stage::{
        tests::{load, EDITION},
        PANEL,
    },
    row_fold::rows_on_one_side_sql,
};

const DEFINITION: &str =
    include_str!("../../../../../datasets/by-pnu/register-masters/dataset.yaml");

#[test]
fn a_definition_past_the_closed_list_is_refused() {
    let files = [("document.sql", "SELECT 1")];
    for (from, to) in [
        ("split: sido", "split: sigungu"),
        ("split: sido", "split: sido\nretries: 3"),
        ("key: [pnu]", "key: [mgmt_key]"),
        ("- mgmt_key", "- no_such_column"),
        ("silver.building_register_master", "silver.no_such_table"),
        ("registers:", "Registers; DROP:"),
        ("sql: document.sql", "sql: other.sql"),
    ] {
        assert!(DEFINITION.contains(from), "{from}");
        let changed = DEFINITION.replacen(from, to, 1);
        assert!(DatasetStage::of(&changed, &files).is_err(), "{to}");
    }
    assert!(DatasetStage::of(DEFINITION, &files).is_ok());
}

/// The folder's rows and the parcel document's own, on the document's made-up parcels: `columns` of them.
fn sides(connection: &Connection, columns: &str) -> anyhow::Result<(i64, i64, i64)> {
    let folder = parcel_land()?;
    let stages: [(&str, &dyn KindVersionsStage); 2] =
        [("stage_rows", &PANEL), ("folder_rows", &folder)];
    for (rows, stage) in stages {
        read_for_test(stage, connection, EDITION, "")?;
        stage.create_built(connection)?;
        stage.build(
            connection,
            true,
            "999990000000000001",
            "2099-03-01T00:00:00Z",
        )?;
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {rows} AS SELECT {columns} FROM built"
        ))?;
    }
    Ok(connection.query_row(
        &format!(
            "SELECT (SELECT count(*) FROM folder_rows), * FROM ({})",
            rows_on_one_side_sql("stage_rows", "folder_rows")
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?)
}

#[test]
fn the_land_folder_gives_every_served_parcel_the_zonings_of_its_document() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    // Beside the document's own codes: a walk longer than the bound, one just inside it, a loop, a code listed twice
    // with two parents, and a parent that is no code of the list but is an anchor.
    let chain = |name: &str, steps: usize| -> String {
        (0..steps)
            .map(|step| {
                let parent = if step + 1 == steps {
                    "UQA100".to_owned()
                } else {
                    format!("{name}{}", step + 1)
                };
                format!("('{name}{step}', '{parent}', TIMESTAMP '2099-01-01', NULL), ")
            })
            .collect::<Vec<_>>()
            .concat()
    };
    let codes = format!(
        "{}{}('LOOP1', 'LOOP2', TIMESTAMP '2099-01-01', NULL), ('LOOP2', 'LOOP1', TIMESTAMP '2099-01-01', NULL), \
         ('TWICE', 'UQA100', TIMESTAMP '2099-01-01', NULL), ('TWICE', 'UQB001', TIMESTAMP '2099-01-01', NULL), \
         ('LISTED', ' UQA400 ', TIMESTAMP '2099-01-01', NULL)",
        chain("IN", 15),
        chain("OUT", 16)
    );
    let on_parcel = ["IN0", "OUT0", "LOOP1", "TWICE", "LISTED"]
        .map(|code| {
            format!("('9999910100100040000', '2', '{code}', ' {code} ', 's2', TIMESTAMP '2099-02-01', NULL)")
        })
        .join(", ");
    load(
        &connection,
        &format!(
            "INSERT INTO silver_land_use_zone_code VALUES {codes}; INSERT INTO silver_land_use_plan VALUES {on_parcel};"
        ),
    )?;
    assert_eq!(sides(&connection, "pnu, zonings_json")?, (4, 0, 0));
    let held: String = connection.query_row(
        "SELECT zonings_json FROM folder_rows WHERE pnu = '9999910100100040000'",
        [],
        |row| row.get(0),
    )?;
    for (code, anchored) in [
        ("IN0", true),
        ("OUT0", false),
        ("LOOP1", false),
        ("TWICE", true),
        ("LISTED", true),
    ] {
        assert_eq!(
            held.contains(&format!("\"{code}\"")),
            anchored,
            "{code}: {held}"
        );
    }
    Ok(())
}

#[test]
fn a_code_whose_anchor_moved_names_the_parcels_that_hold_it() -> anyhow::Result<()> {
    // One code of the parcel's own, and one between it and its anchor that no parcel holds.
    const BETWEEN: &str = "\
        UPDATE silver_land_use_zone_code SET parent_ucode = 'UQC100' WHERE ucode = 'UQC110'; \
        INSERT INTO silver_land_use_zone_code VALUES ('UQC100', 'UQC001', TIMESTAMP '2099-01-01', NULL);";
    let named = |stage: &dyn KindVersionsStage, moved: &str| -> anyhow::Result<Vec<String>> {
        let connection = Connection::open_in_memory()?;
        load(&connection, BETWEEN)?;
        read_for_test(stage, &connection, EDITION, "_old")?;
        load(
            &connection,
            &format!("{BETWEEN} UPDATE silver_land_use_zone_code SET parent_ucode = 'UQD001' WHERE ucode = '{moved}';"),
        )?;
        read_for_test(stage, &connection, EDITION, "")?;
        changed_for_test(stage, &connection)?;
        let named = connection
            .prepare("SELECT pnu FROM targets ORDER BY pnu")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(named)
    };
    for moved in ["UQC110", "UQC100"] {
        let folder = named(&parcel_land()?, moved)?;
        assert_eq!(folder, ["9999910100100040000"], "{moved}");
        assert_eq!(folder, named(&PANEL, moved)?, "{moved}");
    }
    Ok(())
}

#[test]
fn a_lookup_is_refused_without_a_key_the_parcels_rows_hold_or_under_a_taken_name() {
    let definition = include_str!("../../../../../datasets/by-pnu/parcel-land/dataset.yaml");
    let files = [
        ("document.sql", "SELECT 1"),
        ("zone_anchors.sql", "SELECT 1"),
    ];
    for (from, to) in [
        ("key: zone_code", "key: ucode"),
        ("sql: zone_anchors.sql", "sql: other.sql"),
        ("zone_anchors:\n", "source:\n"),
        (
            "table: silver.parcel_boundary",
            "table: silver.parcel_boundary\n    columns: [pnu]",
        ),
    ] {
        assert!(definition.contains(from), "{from}");
        assert!(
            DatasetStage::of(&definition.replacen(from, to, 1), &files).is_err(),
            "{to}"
        );
    }
    assert!(DatasetStage::of(definition, &files).is_ok());
}
