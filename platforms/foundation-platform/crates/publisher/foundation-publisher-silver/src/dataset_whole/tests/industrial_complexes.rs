//! The codes carried to the ones in force, a split code dropped, the finest level naming the levels above, the 시도's
//! name, and content that is the same whatever the build stamps.

use duckdb::Connection;

use super::{empty_inputs, fill, folder, STAMP};
use crate::{input_source::Source, whole_table_stage::content_for_test};

const FOLDER: &str = "gold/industrial_complex_profile";

/// Complexes by id, 시도, 시군구, 법정동 and name (SQL literals), and the codes they stand on.
fn load(connection: &Connection, complexes: &[[&str; 5]]) -> anyhow::Result<()> {
    connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
    empty_inputs(connection, folder(FOLDER)?)?;
    let rows = complexes
        .iter()
        .map(|[id, sido, sigungu, dong, name]| {
            format!(
                "SELECT {id} AS complex_id, 'code-' || {id} AS official_complex_code, {name} AS complex_name, \
                 '일반' AS complex_kind, '완료' AS status, {sido} AS sido_code, {sigungu} AS sigungu_code, \
                 {dong} AS primary_bjdong_code, 1234.5 AS official_area_sqm, 'synthetic-2099' AS source_snapshot_id, \
                 TIMESTAMP '2099-01-01' AS valid_from_utc, TIMESTAMP '2099-01-01' AS ingested_at_utc"
            )
        })
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    fill(connection, "silver.industrial_complex", &rows)?;
    // A square in EPSG:4326 around a point in the reserved synthetic coordinates: its middle is the point.
    fill(
        connection,
        "gold.industrial_complex_boundary",
        "SELECT 'kept' AS complex_id, 4326 AS geometry_srid, 1 AS version_seq, \
           ST_AsWKB(ST_GeomFromText('POLYGON((127.1231 36.1231, 127.1233 36.1231, 127.1233 36.1233, \
             127.1231 36.1233, 127.1231 36.1231))')) AS geometry_wkb",
    )?;
    fill(
        connection,
        "silver.legal_dong_code_current",
        "SELECT * FROM (VALUES ('9999910100', '9899910100', 'current'), ('9999200000', NULL, 'split'), \
           ('9999100000', '9999100000', 'current')) t(code, current_code, status)",
    )?;
    fill(
        connection,
        "silver.legal_dong_code",
        "SELECT *, DATE '2099-01-01' AS snapshot_date, 'r' AS source_record_id, \
           TIMESTAMP '2099-01-01' AS ingested_at_utc \
         FROM (VALUES ('9900000000', '가상도', '존재'), ('9999100000', '가상도 하나시', '존재'), \
           ('9800000000', '옛가상도', '폐지'), ('9811000000', '새가상도 둘시', '존재'), \
           ('9899910100', '새가상도 셋시 넷동', '존재')) t(region_cd, full_name, status)",
    )
}

fn build(connection: &Connection, snapshots: &str, stamp: &str) -> anyhow::Result<u64> {
    folder(FOLDER)?.build_from(connection, &Source::Local, snapshots, stamp)
}

#[test]
fn the_codes_are_carried_to_the_current_ones_and_named() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(
        &connection,
        &[
            // It stands on no code its register gives.
            ["'bare'", "NULL", "'99'", "NULL", "'넷단지'"],
            ["'kept'", "'99'", "'99991'", "'9999110200'", "'셋단지'"],
            // The 법정동 moved 시도: its 시군구 and 시도 follow it.
            ["'moved'", "'99'", "'99999'", "'9999910100'", "'하나단지'"],
            // The 시군구 split: no 시군구, the 시도 its own code.
            ["'split'", "'99'", "'99992'", "NULL", "'둘단지'"],
        ],
    )?;
    assert_eq!(build(&connection, "6/7/8/9", STAMP)?, 4);
    let found = connection
        .prepare(
            "SELECT concat_ws(' ', complex_id, coalesce(sido_code, '-'), coalesce(sigungu_code, '-'), \
               coalesce(sido_name, '-'), round(lon, 4), round(lat, 4)) FROM built ORDER BY complex_id",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        found,
        [
            "bare - - -",
            "kept 99 99991 가상도 127.1232 36.1232",
            // 98 has no row of its own in force: the smallest code under it names it.
            "moved 98 98999 새가상도",
            "split 99 - 가상도",
        ]
    );
    let stamps: String = connection.query_row(
        "SELECT concat_ws(' ', source_snapshot_id, iceberg_snapshot_id, parcel_count, \
           epoch(published_at_utc) = epoch(CAST(? AS TIMESTAMPTZ))) \
         FROM built WHERE complex_id = 'kept'",
        [STAMP],
        |row| row.get(0),
    )?;
    assert_eq!(stamps, "synthetic-2099 6/7/8/9 0 true");
    Ok(())
}

#[test]
fn a_later_build_of_the_same_rows_changes_no_content() -> anyhow::Result<()> {
    let dataset = folder(FOLDER)?;
    let connection = Connection::open_in_memory()?;
    let complex = |name| [["'kept'", "'99'", "'99991'", "'9999110200'", name]];
    load(&connection, &complex("'셋단지'"))?;
    build(&connection, "6/7/8/9", STAMP)?;
    let first = content_for_test(&connection, dataset.contract)?;
    build(&connection, "6/8/8/9", "2099-02-03T00:00:00Z")?;
    assert_eq!(content_for_test(&connection, dataset.contract)?, first);
    load(&connection, &complex("'넷단지'"))?;
    build(&connection, "6/8/8/9", "2099-02-03T00:00:00Z")?;
    assert_ne!(content_for_test(&connection, dataset.contract)?, first);
    Ok(())
}
