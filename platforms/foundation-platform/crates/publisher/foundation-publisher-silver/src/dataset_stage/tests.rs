//! The closed list of `dataset.yaml`. That a folder builds the rows of the stage it replaces is that
//! stage's test over its own made-up inputs ([`beside_stage`]), but for the land folder's, which are here.

use duckdb::Connection;

use super::{parcel_land, DatasetStage};
use crate::{
    kind_versions_stage::{build_in_parts, changed_for_test, read_for_test, KindVersionsStage},
    parcel_panel_stage::{
        tests::{load, EDITION},
        PANEL,
    },
    row_fold::{content_columns, rows_on_one_side_sql},
};
use lakehouse_domain::{GOLD_PARCEL_PANEL, PLACE_RESOLVER_COLUMNS};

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

/// The folder's documents and those of them with a place id, then the rows only the stage and only the folder built,
/// digest and all, from the inputs `connection` holds.
///
/// # Errors
/// Either side does not build.
pub fn beside_stage(
    connection: &Connection,
    stage: &dyn KindVersionsStage,
    folder: &DatasetStage,
    edition: &str,
) -> anyhow::Result<[(i64, i64); 2]> {
    assert_eq!(folder.inputs(), stage.inputs());
    let stages: [(&str, &dyn KindVersionsStage); 2] =
        [("stage_rows", stage), ("folder_rows", folder)];
    for (rows, stage) in stages {
        read_for_test(stage, connection, edition, "")?;
        build_in_parts(
            stage,
            connection,
            true,
            "999990000000000001",
            "2099-01-03T00:00:00Z",
        )?;
        connection.execute_batch(&format!("CREATE OR REPLACE TABLE {rows} AS FROM built"))?;
    }
    let pair = |sql: &str| -> anyhow::Result<(i64, i64)> {
        Ok(connection.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?)))?)
    };
    Ok([
        pair("SELECT count(*), count(place_id) FROM folder_rows")?,
        pair(&rows_on_one_side_sql("stage_rows", "folder_rows"))?,
    ])
}

/// The folder's rows and the parcel document's own, on the document's made-up parcels: what they say.
fn sides(connection: &Connection) -> anyhow::Result<(i64, i64, i64)> {
    // The driver fills the place's unit and code period after either build.
    let columns = content_columns(&GOLD_PARCEL_PANEL)
        .into_iter()
        .filter(|column| !PLACE_RESOLVER_COLUMNS.contains(column))
        .collect::<Vec<_>>()
        .join(", ");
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
fn the_land_folder_gives_every_served_parcel_its_document() -> anyhow::Result<()> {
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
    assert_eq!(sides(&connection)?, (4, 0, 0));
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

/// The parcels `stage` builds again between two reads, the made-up inputs with `before` and with `after`.
fn moved_parcels(
    stage: &dyn KindVersionsStage,
    before: &str,
    after: &str,
) -> anyhow::Result<Vec<String>> {
    let connection = Connection::open_in_memory()?;
    load(&connection, before)?;
    read_for_test(stage, &connection, EDITION, "_old")?;
    load(&connection, after)?;
    read_for_test(stage, &connection, EDITION, "")?;
    changed_for_test(stage, &connection)?;
    let named = connection
        .prepare("SELECT pnu FROM targets ORDER BY pnu")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(named)
}

#[test]
fn a_code_whose_anchor_moved_names_the_parcels_that_hold_it() -> anyhow::Result<()> {
    // One code of the parcel's own, and one between it and its anchor that no parcel holds.
    const BETWEEN: &str = "\
        UPDATE silver_land_use_zone_code SET parent_ucode = 'UQC100' WHERE ucode = 'UQC110'; \
        INSERT INTO silver_land_use_zone_code VALUES ('UQC100', 'UQC001', TIMESTAMP '2099-01-01', NULL);";
    for moved in ["UQC110", "UQC100"] {
        let after = format!(
            "{BETWEEN} UPDATE silver_land_use_zone_code SET parent_ucode = 'UQD001' WHERE ucode = '{moved}';"
        );
        let folder = moved_parcels(&parcel_land()?, BETWEEN, &after)?;
        assert_eq!(folder, ["9999910100100040000"], "{moved}");
        assert_eq!(folder, moved_parcels(&PANEL, BETWEEN, &after)?, "{moved}");
    }
    Ok(())
}

/// The bridge says the place of the first parcel stands under a code of another 법정동 now.
const RENUMBERED: &str = "\
    INSERT INTO gold_place_id_bridge VALUES \
      ('parcel', '99', 'moved', '9999910100100010000', '2098-01-01', '2099-01-01', NULL, 'r', NULL, NULL, 1, NULL), \
      ('parcel', '99', 'moved', '9999910300100990000', '2099-01-01', NULL, NULL, 'r', NULL, NULL, 1, NULL);";
const RENAMED: &str = "\
    UPDATE silver_legal_dong_code SET full_name = '합성시 다른동' \
      WHERE region_cd = '9999910300' AND snapshot_date = DATE '2099-02-01';";

#[test]
fn a_parcel_is_named_by_its_latest_official_number() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, RENUMBERED)?;
    assert_eq!(sides(&connection)?, (4, 0, 0));
    let named: String = connection.query_row(
        "SELECT legal_dong_json FROM folder_rows WHERE pnu = '9999910100100010000'",
        [],
        |row| row.get(0),
    )?;
    assert!(named.contains("합성시 새동"), "{named}");
    Ok(())
}

#[test]
fn a_moved_name_or_official_number_names_the_same_parcels_as_the_document() -> anyhow::Result<()> {
    for (before, after, expected) in [
        ("", RENAMED.to_owned(), 1),
        ("", RENUMBERED.to_owned(), 1),
        (RENUMBERED, format!("{RENUMBERED}{RENAMED}"), 2),
    ] {
        let named = |stage: &dyn KindVersionsStage| moved_parcels(stage, before, &after);
        let folder = named(&parcel_land()?)?;
        assert_eq!(folder.len(), expected, "{folder:?}");
        assert_eq!(folder, named(&PANEL)?);
    }
    Ok(())
}

#[test]
fn two_rows_of_a_parcel_and_a_transfer_without_its_sequence_are_refused() -> anyhow::Result<()> {
    for (extra, refusal) in [
        (
            "INSERT INTO silver_land_characteristic FROM silver_land_characteristic WHERE area_m2 > 0;",
            "토지특성",
        ),
        (
            "INSERT INTO silver_land_forest_ledger FROM silver_land_forest_ledger WHERE co_owner_count > 0;",
            "임야대장",
        ),
        (
            "INSERT INTO silver_land_transfer_history VALUES ('9999910100100010000', 9, ' ', '1', 'x', NULL, NULL, \
             '대', 1.0, NULL, 's1', TIMESTAMP '2099-01-01', NULL);",
            "토지이동이력",
        ),
    ] {
        let connection = Connection::open_in_memory()?;
        load(&connection, extra)?;
        let folder = parcel_land()?;
        read_for_test(&folder, &connection, EDITION, "")?;
        folder.create_built(&connection)?;
        let refused = folder.build(
            &connection,
            true,
            "999990000000000001",
            "2099-03-01T00:00:00Z",
        );
        let Err(why) = refused else {
            anyhow::bail!("{refusal}: taken");
        };
        assert!(format!("{why:#}").contains(refusal), "{why:#}");
    }
    Ok(())
}

#[test]
fn a_lookup_is_refused_without_a_key_the_parcels_rows_hold_or_under_a_taken_name() {
    let definition = include_str!("../../../../../datasets/by-pnu/parcel-land/dataset.yaml");
    let files = [
        ("document.sql", "SELECT 1"),
        ("legal_dongs.sql", "SELECT 1"),
        ("zone_anchors.sql", "SELECT 1"),
    ];
    for (from, to) in [
        ("key: zone_code", "key: ucode"),
        ("sql: zone_anchors.sql", "sql: other.sql"),
        ("zone_anchors:\n", "source:\n"),
        (
            "table: gold.place_id_registry",
            "table: gold.place_id_registry\n    columns: [current_code]",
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
