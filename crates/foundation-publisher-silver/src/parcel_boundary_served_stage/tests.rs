use super::*;
use crate::input_source::Source;
use crate::kind_versions_stage::{load_ranged, read_for_test};

#[test]
fn a_handoff_line_is_the_one_the_spark_job_wrote() {
    assert_eq!(
        handoff_line("9999910100100010000", &[0x01, 0x03, 0, 0, 0], "edit"),
        r#"{"feature_id":"9999910100100010000","geometry_srid":4326,"geometry_wkb_hex":"0103000000","origin":"edit","properties":{}}"#
    );
}

/// The places born in 시도 98, whose numbers all begin with 99 since: two the served edition draws, one
/// it draws under the number that took the place of the one an earlier edition drew, and one only an
/// earlier edition drew. The edition still draws a number no place holds.
fn inputs(connection: &Connection) -> anyhow::Result<()> {
    connection.execute_batch(&crate::place_door::test_places(&[
        ("pl-1", "9899910100", &["9999910100100010000"]),
        ("pl-2", "9899910100", &["9999910100100020000"]),
        (
            "pl-3",
            "9899920200",
            &["9999920300100010000", "9999920200100010000"],
        ),
        ("pl-4", "9899920200", &["9999920200100020000"]),
    ]))?;
    connection.execute_batch(
        "CREATE TABLE silver_parcel_boundary (pnu VARCHAR, geometry_wkb BLOB,
           geometry_checksum_sha256 VARCHAR, source_snapshot_id VARCHAR, valid_to_utc TIMESTAMP);
         INSERT INTO silver_parcel_boundary VALUES
           ('9999910100100010000', '\\x01'::BLOB, 'aa', 'edition-b', NULL),
           ('9999910100100020000', '\\x02'::BLOB, 'bb', 'edition-b', NULL),
           ('9999920200100010000', '\\x03'::BLOB, 'before', 'edition-a', NULL),
           ('9999920300100010000', '\\x03'::BLOB, 'cc', 'edition-b', NULL),
           ('9999920200100020000', '\\x04'::BLOB, 'dd', 'edition-a', NULL),
           ('9999920200100030000', '\\x05'::BLOB, 'ee', 'edition-b', NULL);",
    )?;
    Ok(())
}

/// Each built row's place, the unit it lies under, the number it shows, its shape and its edition.
fn built(connection: &Connection) -> anyhow::Result<Vec<[String; 5]>> {
    Ok(connection
        .prepare(
            "SELECT place_id, place_unit, pnu, geometry_checksum_sha256, source_snapshot_id \
             FROM built WHERE origin = 'source' ORDER BY place_id",
        )?
        .query_map([], |row| {
            Ok([
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ])
        })?
        .collect::<Result<_, _>>()?)
}

#[test]
fn the_built_rows_are_the_places_shapes_and_the_digest_is_the_sql_s() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    inputs(&connection)?;
    let load = |range: &str| {
        load_ranged(
            &SERVED_BOUNDARIES,
            &connection,
            &Source::Local,
            "edition-b",
            range,
        )
    };
    let build = |all: bool| {
        crate::kind_versions_parts::build_in_parts(
            &SERVED_BOUNDARIES,
            &connection,
            all,
            "42",
            "2099-01-01T00:00:00Z",
        )
    };
    let renumbered = [
        "pl-3",
        "9899920200",
        "9999920300100010000",
        "cc",
        "edition-b",
    ];
    // As the shared driver reads a 시도: the spools, then the edition by the 시도's range.
    read_for_test(&SERVED_BOUNDARIES, &connection, "edition-b", "")?;
    assert_eq!(load("(place_unit >= '98')")?, 4);
    build(true)?;
    assert_eq!(
        built(&connection)?,
        [
            [
                "pl-1",
                "9899910100",
                "9999910100100010000",
                "aa",
                "edition-b"
            ],
            [
                "pl-2",
                "9899910100",
                "9999910100100020000",
                "bb",
                "edition-b"
            ],
            renumbered,
            [
                "pl-4",
                "9899920200",
                "9999920200100020000",
                "dd",
                "edition-a"
            ],
        ]
    );
    let (digest, through): (String, i64) = connection.query_row(
        "SELECT row_digest, edits_through_change_seq FROM built WHERE place_id = 'pl-3'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(digest, row_digest("9999920300100010000", "cc", "source"));
    assert_eq!(through, 0);
    // A partial run builds the places it names and no other.
    connection.execute_batch(
        "CREATE TABLE targets AS SELECT 'pl-3' AS place_id, '9899920200' AS place_unit;",
    )?;
    SERVED_BOUNDARIES.create_built(&connection)?;
    load("(place_unit >= '98999') AND place_id IN (SELECT place_id FROM targets)")?;
    build(false)?;
    assert_eq!(built(&connection)?, [renumbered]);
    assert!(SERVED_BOUNDARIES
        .build(&connection, true, "1'", "x")
        .is_err());
    Ok(())
}
