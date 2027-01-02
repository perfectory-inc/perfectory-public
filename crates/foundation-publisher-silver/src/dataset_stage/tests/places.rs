//! Which rows a section's places have, and how a run reads and cuts them: on made-up sections of one or two inputs.

use std::collections::BTreeMap;

use duckdb::Connection;
use serde_json::json;

use super::{contract, sections::section, DatasetStage, DEFINITION};
use crate::{
    duckdb_parquet_stage::{contract_table, open_engine},
    input_source::Source,
    kind_versions_parts::{build_cut, build_in_parts, Cut},
    kind_versions_stage::{
        account_for_test, changed_for_test, forget, load_region, partial_for_test, read_for_test,
        spool, spool_door, spool_rows, sql_dir, KindVersionsStage,
    },
    place_door::{test_codes, test_places, NUMBERS_SOURCE},
    place_id_join::PLACES_SOURCE,
};

const EDITION: &str = "synthetic__parcel-209906";
const LOT: &str = "9999910100100010000";
const OTHER: &str = "9999910200100010000";
const FACTORIES: &str = "silver.registered_factory";

/// The names of the factories on a lot.
const NAMES: &str = "\
title: 공장 이름
file: slow
reads:
  factories:
    table: silver.registered_factory
    source: 등록공장
    columns: [company_name]
value: {type: array, items: {type: string}}
";

/// The value of each place, as its text.
type Values = BTreeMap<String, String>;

fn names() -> anyhow::Result<DatasetStage> {
    let sql = "SELECT place_id, list(company_name ORDER BY company_name) AS value \
               FROM factories GROUP BY place_id";
    DatasetStage::of(NAMES, &[("document.sql", sql)])
}

/// Makes `table` hold `rows` of its `columns` alone.
fn put<const N: usize>(
    connection: &Connection,
    table: &str,
    columns: &str,
    rows: &[[&str; N]],
) -> anyhow::Result<()> {
    let rows = rows
        .iter()
        .map(|row| format!("('{}')", row.join("', '")))
        .collect::<Vec<_>>()
        .join(", ");
    contract_table(
        connection,
        contract(table)?,
        &Source::Local.of(table)?,
        &format!("SELECT * FROM (VALUES {rows}) v({columns})"),
    )
}

/// Makes the list of factories hold `rows`, each a number as the source writes it and a name.
fn list(connection: &Connection, rows: &[[&str; 2]]) -> anyhow::Result<()> {
    put(connection, FACTORIES, "pnu, company_name", rows)
}

/// What a build of the loaded 시도 gives: of every place, or of those `targets` names.
fn given(stage: &DatasetStage, connection: &Connection, all: bool) -> anyhow::Result<Values> {
    stage.create_built(connection)?;
    stage.build(connection, all, "0", "0")?;
    built(connection)
}

fn built(connection: &Connection) -> anyhow::Result<Values> {
    Ok(connection
        .prepare("SELECT place_id, value FROM built")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?)
}

fn told(values: &[(&str, &str)]) -> Values {
    values
        .iter()
        .map(|(place, value)| ((*place).to_owned(), (*value).to_owned()))
        .collect()
}

/// A run loads a 시도 at a time. One no row of an input lies in is built beside the others, and one no place was born in
/// loads empty.
#[test]
fn a_sido_is_loaded_alone_and_with_no_row_of_an_input() -> anyhow::Result<()> {
    let (stage, connection) = (names()?, open_engine(None, None)?);
    let bare = LOT.replacen("99", "98", 1);
    connection.execute_batch(&test_places(&[
        ("lot", &LOT[..10], &[LOT]),
        ("bare", &bare[..10], &[&bare]),
    ]))?;
    list(&connection, &[[LOT, "가"]])?;
    let dir = tempfile::tempdir()?;
    let spooled = spool(
        &stage,
        &connection,
        &Source::Local,
        EDITION,
        None,
        "",
        dir.path(),
    )?;
    assert_eq!(spooled.sidos.iter().collect::<Vec<_>>(), ["98", "99"]);
    for (sido, places, values) in [
        ("97", 0, told(&[])),
        ("98", 1, told(&[])),
        ("99", 1, told(&[("lot", "[\"가\"]")])),
    ] {
        load_region(&stage, &connection, dir.path(), "", sido)?;
        let served: i64 =
            connection.query_row("SELECT count(*) FROM served", [], |row| row.get(0))?;
        assert_eq!(served, places, "{sido}");
        assert_eq!(given(&stage, &connection, true)?, values, "{sido}");
    }
    assert!(load_region(&stage, &connection, dir.path(), "", "9'").is_err());
    Ok(())
}

/// A 시도 is built in parts, for what one of them holds in memory: together they give what one statement would, and a
/// partial run builds only those its targets name.
#[test]
fn the_parts_of_a_sido_give_what_one_statement_would() -> anyhow::Result<()> {
    let (stage, connection) = (names()?, open_engine(None, None)?);
    connection.execute_batch(&test_places(&[
        ("lot", &LOT[..10], &[LOT]),
        ("other", &OTHER[..10], &[OTHER]),
    ]))?;
    list(&connection, &[[LOT, "나"], [LOT, "가"], [OTHER, "다"]])?;
    read_for_test(&stage, &connection, EDITION, "")?;
    let views = || -> anyhow::Result<i64> {
        Ok(connection.query_row(
            "SELECT count(*) FROM duckdb_views() WHERE NOT internal",
            [],
            |row| row.get(0),
        )?)
    };
    let of_the_read = views()?;
    let whole = given(&stage, &connection, true)?;
    assert_eq!(whole.len(), 2);
    // One 시군구, and its two 동 once it holds more rows than a part may, or is cut by them.
    for (digits, rows, parts) in [(5, u64::MAX, 1), (5, 1, 2), (10, 1, 2)] {
        stage.create_built(&connection)?;
        let cut = Cut { digits, rows };
        let made = build_cut(&stage, &connection, true, "0", "0", &cut)?;
        assert_eq!(made, parts, "{digits} digits, {rows} rows");
        assert_eq!(built(&connection)?, whole, "{digits} digits, {rows} rows");
    }
    stage.create_built(&connection)?;
    connection.execute_batch(
        "CREATE OR REPLACE TABLE targets AS SELECT 'other' AS place_id, '9999910200' AS place_unit;",
    )?;
    let cut = Cut { digits: 5, rows: 1 };
    let made = build_cut(&stage, &connection, false, "0", "0", &cut)?;
    assert_eq!(
        (made, built(&connection)?),
        (1, told(&[("other", "[\"다\"]")]))
    );
    // The 시도's tables have their names back and nothing of the split is left.
    let left: i64 = connection.query_row(
        "SELECT count(*) FROM duckdb_tables() WHERE table_name = 'build_part' \
           OR ends_with(table_name, '__region')",
        [],
        |row| row.get(0),
    )?;
    assert_eq!((left, views()?), (0, of_the_read));
    Ok(())
}

/// The largest part production holds, under a quarter of production's memory: a 시군구 of 1,300,000 owner rows. A build
/// that went back to one statement a 시도, or a statement that holds more than its part, fails here before it fails in
/// production.
#[test]
fn the_largest_sigungu_builds_inside_a_gibibyte() -> anyhow::Result<()> {
    const LOTS: i64 = 325_000;
    const OWNERS_A_LOT: i64 = 4;
    let spill = tempfile::tempdir()?;
    let connection = open_engine(None, None)?;
    connection.execute_batch(&format!(
        "SET memory_limit = '1GiB'; SET temp_directory = '{}'; SET threads = 4;",
        sql_dir(spill.path())?
    ))?;
    // A place id as long as production's.
    connection.execute_batch(&format!(
        "CREATE TABLE served AS \
           SELECT lpad(lot::VARCHAR, 36, '0') AS place_id, '9999910100' AS place_unit, \
             '9999910100' || lpad(lot::VARCHAR, 9, '0') AS pnu FROM range({LOTS}) t(lot); \
         CREATE TABLE owners AS \
           SELECT place_id, place_unit, NULL::VARCHAR AS collective_building_serial_no, '01' AS ownership_kind_code, \
             '개인' AS ownership_kind_name, '매매' AS ownership_change_reason, '20200101' AS ownership_changed_on, \
             NULL::INTEGER AS source_row_count \
           FROM served, range({OWNERS_A_LOT}); \
         CREATE TABLE ledgers AS \
           SELECT place_id, place_unit, NULL::VARCHAR AS ownership_kind_code, NULL::VARCHAR AS ownership_kind_name, \
             NULL::INTEGER AS co_owner_count FROM served WHERE false;"
    ))?;
    let stage = section("parcel/ownership")?;
    stage.prepare(&connection, &Source::Local, "")?;
    stage.create_built(&connection)?;
    let parts = build_in_parts(stage, &connection, true, "0", "0")?;
    assert_eq!(parts, 1, "every made-up lot is in one 시군구");
    let (lots, owners): (i64, i64) = connection.query_row(
        "SELECT count(*), sum((value ->> '$.owner_total')::BIGINT)::BIGINT FROM built",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((lots, owners), (LOTS, LOTS * OWNERS_A_LOT));
    Ok(())
}

/// The registry knows the numbers of its own editions. A row under a code its 동 had before the first of them, or took
/// after the last, lies on the lot of the same other nine digits, where every change took the 동 whole and the
/// registry has that lot.
#[test]
fn a_number_under_another_code_of_its_dong_is_the_same_lot_s() -> anyhow::Result<()> {
    let (stage, connection) = (names()?, open_engine(None, None)?);
    let listed = [
        // Under the code before the one in force, and the one before that.
        ["9999930100100010000", "가"],
        ["9999940100100010000", "나"],
        // Under the code the 동 took after the registry's last edition.
        ["9999910700100010000", "다"],
        // A number a place has held is that place's.
        ["9999930100100030000", "라"],
        // The registry has no such lot, and of two 동 made into one each had a lot of the number.
        ["9999930100100020000", "마"],
        ["9999950100100010000", "바"],
    ];
    list(&connection, &listed)?;
    connection.execute_batch(&test_places(&[
        ("site", "9999910100", &[LOT]),
        ("later", "9999910600", &["9999910600100010000"]),
        ("held", "9999930100", &["9999930100100030000"]),
        ("same_lot", "9999910100", &["9999910100100030000"]),
        ("joined", "9999910300", &["9999910300100010000"]),
    ]))?;
    read_for_test(&stage, &connection, EDITION, "_old")?;
    read_for_test(&stage, &connection, EDITION, "")?;
    let held = ("held", "[\"라\"]");
    assert_eq!(given(&stage, &connection, true)?, told(&[held]));
    // The codes come to be known: the two places they give a factory are all that is built again.
    connection.execute_batch(&test_codes(&[
        ("9999910100", &["9999930100", "9999940100"]),
        ("9999910700", &["9999910600"]),
        ("9999910300", &["9999950100"]),
        ("9999910300", &["9999950200"]),
    ]))?;
    read_for_test(&stage, &connection, EDITION, "")?;
    assert_eq!(changed_for_test(&stage, &connection)?, 2);
    // '마' and '바' are in no value. Under the 동's oldest code, lot 3 is two places'.
    assert_eq!(
        account_for_test(&stage, &connection)?,
        json!({
            "rows": {"factories": {"written": 6, "unplaced": 2}}, "numbers_of_two_places": 1
        })
    );
    assert_eq!(
        given(&stage, &connection, true)?,
        told(&[held, ("later", "[\"다\"]"), ("site", "[\"가\",\"나\"]")])
    );
    // A row that is gone names its place by the number it was written under, which nothing else holds.
    let left = listed
        .into_iter()
        .filter(|[_, name]| *name != "나")
        .collect::<Vec<_>>();
    let (_, places) = partial_for_test(
        &stage,
        &connection,
        EDITION,
        &[FACTORIES],
        &|| list(&connection, &listed),
        &|| list(&connection, &left),
    )?;
    assert_eq!(places, 1);
    assert_eq!(
        given(&stage, &connection, false)?,
        told(&[("site", "[\"가\"]")])
    );
    Ok(())
}

/// While a source keeps a lot under both its numbers, the rows of a table whose key is the lot are those under the one it
/// shows. The door stopped none of them.
#[test]
fn a_place_written_under_two_numbers_has_the_rows_of_the_one_it_shows() -> anyhow::Result<()> {
    let sql = "SELECT place_id, list(ownership_kind_name) AS value FROM owners GROUP BY place_id";
    let stage = DatasetStage::of(DEFINITION, &[("document.sql", sql)])?;
    let connection = open_engine(None, None)?;
    connection.execute_batch(&test_places(&[("lot", &OTHER[..10], &[LOT, OTHER])]))?;
    put(
        &connection,
        "silver.land_ownership",
        "pnu, ownership_kind_name",
        &[[OTHER, "개인"], [LOT, "법인"]],
    )?;
    read_for_test(&stage, &connection, EDITION, "")?;
    assert_eq!(
        account_for_test(&stage, &connection)?["rows"],
        json!({"owners": {"written": 2, "unplaced": 0}})
    );
    assert_eq!(
        given(&stage, &connection, true)?,
        told(&[("lot", "[\"법인\"]")])
    );
    Ok(())
}

/// The numbers are read at the pin the run's own places have, so they are an input a run pins.
#[test]
fn places_whose_numbers_are_of_another_release_are_refused() -> anyhow::Result<()> {
    let (stage, connection) = (names()?, open_engine(None, None)?);
    assert!(stage.inputs().contains(&NUMBERS_SOURCE.as_str()));
    connection.execute_batch(&test_places(&[
        ("lot", &LOT[..10], &[LOT]),
        ("other", &OTHER[..10], &[OTHER]),
    ]))?;
    list(&connection, &[[LOT, "가"]])?;
    read_for_test(&stage, &connection, EDITION, "")?;
    connection.execute_batch(&format!(
        "DELETE FROM gold_place_number WHERE pnu = '{OTHER}';"
    ))?;
    assert!(read_for_test(&stage, &connection, EDITION, "").is_err());
    Ok(())
}

/// The base side of a partial run is what moved and nothing else, and the changed places are found once, from the two
/// spools.
#[test]
fn a_partial_run_reads_the_base_of_what_moved_alone() -> anyhow::Result<()> {
    const LINKS: &str = "silver.building_register_sub_parcel";
    let steps = "\
steps:
  links:
    reads:
      sub_parcels: {table: silver.building_register_sub_parcel, columns: [pnu, sub_pnu]}
    sql: links.sql
    columns: [sub_pnu]
value:";
    let sql =
        "SELECT place_id, list(said ORDER BY said) AS value FROM ( \
           SELECT place_id, company_name AS said FROM factories UNION ALL SELECT place_id, sub_pnu FROM links) \
         GROUP BY place_id";
    let stage = DatasetStage::of(
        &NAMES.replacen("value:", steps, 1),
        &[
            ("document.sql", sql),
            ("links.sql", "SELECT pnu, sub_pnu FROM sub_parcels"),
        ],
    )?;
    let connection = open_engine(None, None)?;
    connection.execute_batch(&test_places(&[
        ("lot", &LOT[..10], &[LOT]),
        ("other", &OTHER[..10], &[OTHER]),
    ]))?;
    list(&connection, &[[LOT, "가"], [OTHER, "나"]])?;
    let linked = |lot: &str| {
        let row = ["1", lot, "annex"];
        put(&connection, LINKS, "mgmt_key, pnu, sub_pnu", &[row])
    };
    let run = |moved: &str, base: &str, new: &str| {
        let (base, new) = (|| linked(base), || linked(new));
        partial_for_test(&stage, &connection, EDITION, &[moved], &base, &new)
    };
    let (read, places) = run(LINKS, LOT, OTHER)?;
    assert_eq!(
        (read.compared.as_slice(), places),
        (&["links".to_owned()][..], 2)
    );
    assert!(read.sidos.is_empty());
    assert_eq!(
        given(&stage, &connection, false)?,
        told(&[("lot", "[\"가\"]"), ("other", "[\"annex\",\"나\"]")])
    );
    // The same rows on both sides: no place is named.
    assert_eq!(run(LINKS, OTHER, OTHER)?.1, 0);
    assert_eq!(run(FACTORIES, OTHER, OTHER)?.0.compared, ["factories"]);
    // A move of the places reads the places of the base again, and of its rows none: no step here follows the door.
    let (places, named) = run(PLACES_SOURCE.as_str(), OTHER, OTHER)?;
    assert_eq!(places.sidos.len(), 1);
    assert_eq!(
        (places.compared.as_slice(), named),
        (&["other_numbers".to_owned()][..], 0)
    );
    Ok(())
}

/// A place that took another number is named though no row moved, and a step that follows the door is read again.
#[test]
fn a_partial_run_finds_the_places_whose_number_moved_without_their_rows() -> anyhow::Result<()> {
    const MOVED_TO: &str = "9999910200100020000";
    const THIRD: &str = "9999910300100010000";
    let steps = "\
steps:
  links:
    reads:
      sub_parcels: {table: silver.building_register_sub_parcel, columns: [pnu, sub_pnu]}
    sql: links.sql
    columns: [shown]
value:";
    let sql = "SELECT place_id, list(said ORDER BY said) AS value FROM ( \
           SELECT place_id, company_name AS said FROM factories UNION ALL SELECT place_id, shown FROM links) \
         GROUP BY place_id";
    let follows =
        "SELECT s.pnu, d.shown_pnu AS shown FROM sub_parcels s JOIN door d ON d.pnu = s.sub_pnu";
    let stage = DatasetStage::of(
        &NAMES.replacen("value:", steps, 1),
        &[("document.sql", sql), ("links.sql", follows)],
    )?;
    let connection = open_engine(None, None)?;
    put(
        &connection,
        "silver.building_register_sub_parcel",
        "mgmt_key, pnu, sub_pnu",
        &[["1", LOT, OTHER]],
    )?;
    list(&connection, &[[LOT, "가"], [OTHER, "나"], [THIRD, "다"]])?;
    let standing = |numbers: &[&str]| {
        connection.execute_batch(&test_places(&[
            ("lot", &LOT[..10], &[LOT]),
            ("other", &OTHER[..10], numbers),
            ("third", &THIRD[..10], &[THIRD]),
        ]))?;
        Ok(())
    };
    let (base, new) = (|| standing(&[OTHER]), || standing(&[MOVED_TO, OTHER]));
    let moved = [PLACES_SOURCE.as_str(), NUMBERS_SOURCE.as_str()];
    let (read, named) = partial_for_test(&stage, &connection, EDITION, &moved, &base, &new)?;
    assert_eq!(read.compared, ["links", "other_numbers"]);
    // The lot whose number moved, and the one whose row tells of it.
    assert_eq!(named, 2);
    assert_eq!(
        given(&stage, &connection, false)?,
        told(&[
            ("lot", &format!("[\"{MOVED_TO}\",\"가\"]")),
            ("other", "[\"나\"]")
        ])
    );
    Ok(())
}

/// The kinds of a run read their rows beside one door, and none reads another's: here two whose inputs have one name, and
/// whose sources write a number under the code its 동 had before.
#[test]
fn the_kinds_of_a_run_share_the_door_and_no_row() -> anyhow::Result<()> {
    const FORMER: &str = "9999910900";
    let owners = NAMES
        .replace(FACTORIES, "silver.land_ownership")
        .replace("company_name", "ownership_kind_name");
    let sql = "SELECT place_id, list(ownership_kind_name ORDER BY ownership_kind_name) AS value \
               FROM factories GROUP BY place_id";
    let kinds = [
        names()?,
        DatasetStage::of(&owners, &[("document.sql", sql)])?,
    ];
    let connection = open_engine(None, None)?;
    connection.execute_batch(&test_places(&[("lot", &LOT[..10], &[LOT])]))?;
    connection.execute_batch(&test_codes(&[(&LOT[..10], &[FORMER])]))?;
    let written = format!("{FORMER}{}", &LOT[10..]);
    list(&connection, &[[&written, "가"]])?;
    put(
        &connection,
        "silver.land_ownership",
        "pnu, ownership_kind_name",
        &[[written.as_str(), "법인"]],
    )?;
    let held = tempfile::tempdir()?;
    let (dir, source) = (held.path(), Source::Local);
    spool_door(&connection, &source, "", dir)?;
    let mut values = Vec::new();
    for kind in &kinds {
        spool_rows(kind, &connection, &source, EDITION, None, "", dir)?;
        load_region(kind, &connection, dir, "", "99")?;
        values.push(given(kind, &connection, true)?);
        forget(kind, &connection, dir)?;
        assert!(!dir.join("factories").exists());
        assert!(connection.prepare("FROM factories").is_err());
    }
    assert_eq!(
        values,
        [told(&[("lot", "[\"가\"]")]), told(&[("lot", "[\"법인\"]")])]
    );
    Ok(())
}
