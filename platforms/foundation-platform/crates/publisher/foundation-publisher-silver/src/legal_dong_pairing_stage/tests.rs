//! The pairing's files are what the rules read and wrote (root ADR-0559). Reserved 99999 codes and
//! 2099 dates only.

use anyhow::Context as _;
use chrono::NaiveDate;
use lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name;
use serde_json::{json, Value};

use super::{
    export_changes, export_official_links, export_parcels, export_snapshot, newest_snapshot,
    read_edition_parcels, stage_append, stage_crosswalk, stage_unit, AppendUnit, PolygonCounts,
    APPEND_FILE, CHANGE_TABLE, CROSSWALK_TABLE, LINKS_FILE, PARCELS_FILE, POLYGON_GATE,
    RECORDED_FILE, REQUESTS_FILE, SNAPSHOT_FILE,
};
use crate::duckdb_parquet_stage::DuckDbParquetStage;

fn contract(table: &str) -> anyhow::Result<&'static lakehouse_domain::LakehouseTableContract> {
    industrial_complex_lakehouse_contract_by_table_name(table)
        .with_context(|| format!("no contract {table}"))
}

fn read(path: &std::path::Path) -> anyhow::Result<Value> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

#[test]
fn the_snapshot_and_the_recorded_changes_are_written_as_the_rules_read_them() -> anyhow::Result<()>
{
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(
        "CREATE TABLE snapshots AS SELECT * FROM (VALUES
           ('9999910100', 'ㄱ동', '존재', '9999900000', '20990101', NULL, DATE '2099-01-02', 'bronze/a'),
           ('9999910200', 'ㄴ동', '폐지', '9999900000', NULL, '20990101', DATE '2099-01-02', 'bronze/a'),
           ('9999910300', 'ㄷ동', '존재', '9999900000', NULL, NULL, DATE '2099-01-01', 'bronze/b')
         ) t(region_cd, full_name, status, parent_cd, created_date, abolished_date, snapshot_date, source_record_id);
         CREATE TABLE changes AS SELECT 'pair|rule|9999910200|9999910100' AS change_key, 'pair' AS kind,
           '9999910200' AS old_code, '9999910100' AS new_code, 'dong' AS level, '20990101' AS effective_date,
           'rule' AS source, NULL::VARCHAR AS rule_verdict, NULL::VARCHAR AS detail, 'run-1' AS derivation_run_id,
           to_timestamp(4070908800) AS recorded_at_utc;",
    )?;
    let day = NaiveDate::from_ymd_opt(2099, 1, 2).context("day")?;
    assert_eq!(
        export_snapshot(&stage, "snapshots", day, "bronze/a", directory.path())?,
        2
    );
    let snapshot = read(&directory.path().join(SNAPSHOT_FILE))?;
    assert_eq!(snapshot[1]["region_cd"], "9999910200");
    assert_eq!(snapshot[0]["abolished_date"], Value::Null);
    assert_eq!(snapshot[0].as_object().map(serde_json::Map::len), Some(6));

    let changes = contract(CHANGE_TABLE.as_str())?;
    assert_eq!(
        export_changes(
            &stage,
            changes,
            Some("changes"),
            directory.path(),
            RECORDED_FILE
        )?,
        1
    );
    let recorded = read(&directory.path().join(RECORDED_FILE))?;
    assert_eq!(recorded[0]["recorded_at_utc"], "2099-01-01T00:00:00Z");
    assert_eq!(recorded[0]["detail"], Value::Null);
    // A table nothing was written to holds no change.
    assert_eq!(
        export_changes(&stage, changes, None, directory.path(), RECORDED_FILE)?,
        0
    );
    assert_eq!(read(&directory.path().join(RECORDED_FILE))?, json!([]));
    Ok(())
}

/// Root ADR-0318 §8: the history is events. A load appends only the events the table does not hold,
/// so a link an earlier file appended is read like one the newest file did; a quarantined or earlier
/// one never, and a repeated one once.
/// Every dated, unquarantined link, of every year (root ADR-0645 §4(a): no floor).
#[test]
fn the_official_links_are_every_files_dated_links() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(
        "CREATE TABLE history AS SELECT * FROM (VALUES
           ('9999910100100010000', '9999910200100010000', DATE '2099-02-01', NULL, '99', 'f-1@2099-02-01'),
           ('9999910100100010000', '9999910200100010000', DATE '2099-02-01', NULL, '99', 'f-1@2099-02-01'),
           ('9999910100100020000', '9999910200100020000', DATE '2098-12-31', NULL, '99', 'f-1@2099-02-01'),
           ('9999910100100030000', '9999910200100030000', NULL, 'unparseable_land_mov_ymd', '99', 'f-1@2099-02-01'),
           ('9999910100100040000', '9999910200100040000', DATE '2099-02-02', NULL, '99', 'f-1@2099-03-01')
         ) t(old_pnu, new_pnu, changed_on, quarantine_reason, source_region_code, source_snapshot_id);",
    )?;
    assert_eq!(
        export_official_links(&stage, "history", directory.path())?,
        3
    );
    // The link the first file appended, the older one and the one the next month's file added.
    assert_eq!(
        std::fs::read_to_string(directory.path().join(LINKS_FILE))?,
        "9999910100100010000 9999910200100010000 20990201
9999910100100020000 9999910200100020000 20981231
9999910100100040000 9999910200100040000 20990202
"
    );
    Ok(())
}

#[test]
fn each_parcel_request_is_answered_and_an_edition_not_loaded_is_named() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(
        "CREATE TABLE parcels AS SELECT * FROM (VALUES
           ('9999910100100010000', '1대', '\\x01'::BLOB, 'edition-1'),
           ('9999910100100020000', '2전', '\\x02'::BLOB, 'edition-1'),
           ('9999910100100030000', '3전', NULL, 'edition-1'),
           ('9999910900100010000', '1대', '\\x03'::BLOB, 'edition-1'),
           ('9999910200100010000', '1대', '\\x04'::BLOB, 'edition-2'),
           ('9999910200100090000', '9대', '\\x05'::BLOB, 'edition-2'),
           ('9999910300100020000', '2전', '\\x06'::BLOB, 'edition-2')
         ) t(pnu, jibun, geometry_wkb, source_snapshot_id);",
    )?;
    std::fs::write(
        directory.path().join(REQUESTS_FILE),
        json!([
            {"edition": "209901", "snapshot_id": "edition-1", "codes": ["9999910100"], "key": [], "lots_of": null},
            {"edition": "209902", "snapshot_id": "edition-2", "codes": ["9999910200", "9999910300"], "key": [], "lots_of": 0},
            {"edition": "209903", "snapshot_id": "edition-3", "codes": ["9999910200"], "key": [], "lots_of": null},
            {"edition": "209902", "snapshot_id": "edition-2", "codes": [], "key": [], "lots_of": null},
            {"edition": "209902", "snapshot_id": "edition-2", "codes": ["9999910200"], "key": [], "lots_of": 2}
        ])
        .to_string(),
    )?;
    let answers = export_parcels(&stage, "parcels", directory.path(), None)?;
    let shape = answers
        .iter()
        .map(|answer| (answer.present, answer.file.is_some(), answer.rows))
        .collect::<Vec<_>>();
    assert_eq!(
        shape,
        [
            // The two parcels with a boundary under the code.
            (true, true, 2),
            // Only the 지번 the earlier edition held: lot 9 is left out.
            (true, true, 2),
            // Not loaded: named, not "no parcels".
            (false, false, 0),
            (true, false, 0),
            // Bound by an edition that is not loaded: no 지번 is asked for.
            (true, false, 0),
        ]
    );
    let first = std::fs::read_to_string(
        directory
            .path()
            .join(answers[0].file.as_deref().context("file")?),
    )?;
    let row: Value = serde_json::from_str(first.lines().next().context("line")?)?;
    assert_eq!(
        row,
        json!({"pnu": "9999910100100010000", "jibun": "1대", "wkb": "AQ=="})
    );
    assert_eq!(
        read(&directory.path().join(PARCELS_FILE))?[2],
        json!({"present": false, "file": null, "rows": 0})
    );
    // A shadow run's one 시도: no code is under 98, so no parcel is read.
    let shadow = export_parcels(&stage, "parcels", directory.path(), Some("98"))?;
    assert!(shadow.iter().all(|answer| answer.file.is_none()));
    Ok(())
}

#[test]
fn the_rows_to_append_are_staged_by_their_load_unit_in_order() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let changes = contract(CHANGE_TABLE.as_str())?;
    let line = |seq: u32, unit: &str, what: &str, old: &str| {
        json!({"change_key": format!("pair|x|{old}|9999910100"), "kind": "pair", "old_code": old, "new_code": "9999910100",
               "level": "dong", "effective_date": "20990101", "source": "rule", "rule_verdict": null, "detail": null,
               "derivation_run_id": unit, "seq": seq, "recorded_at_us": 4_070_908_800_000_000_i64, "what": what})
        .to_string()
    };
    std::fs::write(directory.path().join(APPEND_FILE), "")?;
    assert!(stage_append(&stage, changes, directory.path())?.is_empty());
    std::fs::write(
        directory.path().join(APPEND_FILE),
        [
            line(0, "steward:b", "steward", "9999910200"),
            line(1, "run-2", "change", "9999910300"),
            line(2, "run-2", "change", "9999910400"),
        ]
        .join("\n"),
    )?;
    let units = stage_append(&stage, changes, directory.path())?;
    let unit = |unit: &str, steward, rows| AppendUnit {
        unit: unit.to_owned(),
        steward,
        rows,
    };
    assert_eq!(units, [unit("steward:b", true, 1), unit("run-2", false, 2)]);
    stage_unit(&stage, changes, &units[1])?;
    let staged: Vec<(String, i64)> = stage
        .connection()
        .prepare("SELECT old_code, epoch_us(recorded_at_utc) FROM pair_unit")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        staged,
        [
            ("9999910300".to_owned(), 4_070_908_800_000_000),
            ("9999910400".to_owned(), 4_070_908_800_000_000)
        ]
    );
    // One unit holding both kinds is no load the rules wrote.
    std::fs::write(
        directory.path().join(APPEND_FILE),
        [
            line(0, "run-3", "steward", "9999910200"),
            line(1, "run-3", "change", "9999910300"),
        ]
        .join("\n"),
    )?;
    assert!(stage_append(&stage, changes, directory.path()).is_err());
    Ok(())
}

#[test]
fn the_snapshot_to_pair_is_the_newest_and_two_on_that_day_are_refused() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(
        "CREATE TABLE nothing AS SELECT DATE '2099-01-01' AS snapshot_date, 'bronze/a' AS source_record_id LIMIT 0;
         CREATE TABLE one AS SELECT * FROM (VALUES
           (DATE '2099-01-01', 'bronze/a'), (DATE '2099-01-02', 'bronze/b'), (DATE '2099-01-02', 'bronze/b')
         ) t(snapshot_date, source_record_id);
         CREATE TABLE two AS SELECT * FROM one UNION ALL SELECT DATE '2099-01-02', 'bronze/c';",
    )?;
    assert_eq!(newest_snapshot(&stage, "nothing")?, None);
    assert_eq!(
        newest_snapshot(&stage, "one")?,
        Some((
            NaiveDate::from_ymd_opt(2099, 1, 2).context("day")?,
            "bronze/b".to_owned()
        ))
    );
    assert!(newest_snapshot(&stage, "two").is_err());
    Ok(())
}

#[test]
fn a_projection_is_one_build_whose_id_is_its_content() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let projection = |built_at: &str| {
        json!({
            "schema_version": "foundation-platform.sigungu_crosswalk_projection.v2",
            "built_at_utc": built_at,
            "legal_dong_snapshot_date": "2099-01-02",
            "legal_dong_snapshot_record": "bronze/a",
            "change_table": "silver.legal_dong_code_change",
            "change_table_snapshot_id": "7",
            "sido": [{"new_code": "98", "old_codes": ["99", "97"], "effective_date": "2099-01-01"}],
            "sigungu": [{"old_code": "99999", "new_code": "98999", "effective_date": "", "source": "rule"}],
        })
    };
    let contract = contract(CROSSWALK_TABLE.as_str())?;
    let build = stage_crosswalk(&stage, contract, &projection("2099-01-02T00:00:00+00:00"))?;
    assert_eq!(build.rows, 3);
    // When it was built is not what it holds: the same view is the same build.
    assert_eq!(
        stage_crosswalk(&stage, contract, &projection("2099-02-01T00:00:00+00:00"))?.build_id,
        build.build_id
    );
    let sigungu: (String, Option<String>, Option<String>) = stage.connection().query_row(
        "SELECT build_id, effective_date, source FROM crosswalk_build \
         WHERE level = 'sigungu' AND old_code = '99999' AND change_table_snapshot_id = '7'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(
        sigungu,
        (build.build_id.clone(), None, Some("rule".to_owned()))
    );
    let sido: Vec<String> = stage
        .connection()
        .prepare("SELECT old_code FROM crosswalk_build WHERE level = 'sido' ORDER BY old_code")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(sido, ["97", "99"]);
    let mut other = projection("2099-01-02T00:00:00+00:00");
    other["change_table_snapshot_id"] = json!("8");
    assert_ne!(
        stage_crosswalk(&stage, contract, &other)?.build_id,
        build.build_id
    );
    Ok(())
}

/// A synthetic square boundary of 0.0001° a side at (`lon`, `lat`), as WKB SQL.
fn square(lon: f64, lat: f64) -> String {
    let (e, n) = (lon + 0.0001, lat + 0.0001);
    format!("ST_AsWKB(ST_GeomFromText('POLYGON(({lon} {lat}, {e} {lat}, {e} {n}, {lon} {n}, {lon} {lat}))'))")
}

#[test]
fn an_editions_parcels_are_read_with_their_land_and_a_point_is_skipped_and_counted(
) -> anyhow::Result<()> {
    use foundation_publisher_core::acceptance_gates::{Bound, Operator};

    let directory = tempfile::tempdir()?;
    // Installed before the stage closes the file system, as the release loads it by path.
    let stage = DuckDbParquetStage::open_with(directory.path(), |connection| {
        Ok(connection.execute_batch("INSTALL spatial; LOAD spatial;")?)
    })?;
    stage.connection().execute_batch(&format!(
        "CREATE TABLE parcels AS SELECT * FROM (VALUES
           ('9999910100100010000', '1대', {a}, 'synthetic__parcel-209906'),
           ('9999910100100020000', '2전', ST_AsWKB(ST_Point(127.1235, 36.1235)), 'synthetic__parcel-209906'),
           ('9999910200100010000', '1답', {a}, 'synthetic__parcel-209906')
         ) t(pnu, jibun, geometry_wkb, source_snapshot_id);",
        a = square(127.1235, 36.1235)
    ))?;
    let contract = json!({"snapshot_id_prefix": "synthetic__parcel-",
                          "editions": {"209906": {}, "209910": {}}});
    let codes = ["9999910100".to_owned()].into();
    let lenient = Bound {
        operator: Operator::LessOrEqualTo,
        value: 0.5,
    };
    let mut counts = PolygonCounts::new();
    let read = |bound, counts: &mut PolygonCounts, edition: &str, lots| {
        read_edition_parcels(
            &stage, "parcels", &contract, bound, counts, edition, &codes, lots,
        )
    };
    let parcels = read(lenient, &mut counts, "209906", None)?.context("loaded")?;
    let [(pnu, jimok, area)] = parcels.as_slice() else {
        anyhow::bail!("one polygon under the code, not {parcels:?}");
    };
    assert_eq!(
        (pnu.as_str(), jimok.as_str()),
        ("9999910100100010000", "대")
    );
    // The square on a plane at its latitude (the Python rules' measure) is about 99.89 m².
    assert!((area - 99.89).abs() / 99.89 < 0.01, "area {area}");
    assert_eq!(counts["209906"], (2, 1));
    // Bounded to its lots, and judged on the edition's share so far: one point in three.
    let lots = ["100010000".to_owned(), "100020000".to_owned()].into();
    let bounded = read(lenient, &mut counts, "209906", Some(&lots))?.context("loaded")?;
    assert_eq!(bounded.len(), 1);
    assert_eq!(counts["209906"], (4, 2));
    let absent = ["100090000".to_owned()].into();
    assert_eq!(
        read(lenient, &mut counts, "209906", Some(&absent))?,
        Some(Vec::new())
    );
    // An edition the table has not loaded is not "no parcels".
    assert_eq!(read(lenient, &mut counts, "209910", None)?, None);
    // Past the bound, the column is wrong: the run is refused.
    let strict = Bound {
        operator: Operator::LessOrEqualTo,
        value: 0.1,
    };
    let Err(refused) = read(strict, &mut counts, "209906", None) else {
        anyhow::bail!("past the bound, the read is refused");
    };
    assert!(refused.to_string().contains(POLYGON_GATE), "{refused}");
    Ok(())
}
