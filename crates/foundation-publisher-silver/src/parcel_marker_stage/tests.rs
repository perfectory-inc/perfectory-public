use sha2::{Digest, Sha256};

use super::*;
use crate::input_source::Source;
use crate::kind_versions_stage::load_ranged;
use crate::parcel_boundary_served_stage::row_digest;

fn spatial() -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
    Ok(connection)
}

/// Whether the marker point and the centroid of `shape` lie inside it.
fn inside(shape: &str) -> anyhow::Result<(bool, bool)> {
    let connection = spatial()?;
    connection.execute_batch(MARKER_POINT_MACRO)?;
    Ok(connection.query_row(
        &format!(
            "SELECT ST_Within(marker_point(g), g), ST_Within(ST_Centroid(g), g) \
             FROM (SELECT ST_GeomFromText('{shape}') AS g)"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

#[test]
fn a_marker_stands_inside_a_shape_its_centroid_lies_outside_of() -> anyhow::Result<()> {
    // An L, a square ring around a hole, and an L two hundredths as wide as it is long.
    for shape in [
        "POLYGON((0 0, 10 0, 10 1, 1 1, 1 10, 0 10, 0 0))",
        "POLYGON((0 0, 10 0, 10 10, 0 10, 0 0), (1 1, 1 9, 9 9, 9 1, 1 1))",
        "POLYGON((0 0, 10 0, 10 0.05, 0.05 0.05, 0.05 10, 0 10, 0 0))",
    ] {
        assert_eq!(inside(shape)?, (true, false), "{shape}");
    }
    Ok(())
}

#[test]
fn an_empty_shape_has_no_marker_and_a_flat_one_fails_no_run() -> anyhow::Result<()> {
    let connection = spatial()?;
    connection.execute_batch(MARKER_POINT_MACRO)?;
    let (empty, flat): (bool, bool) = connection.query_row(
        "SELECT marker_point(ST_GeomFromText('POLYGON EMPTY')) IS NULL, \
           marker_point(ST_GeomFromText('POLYGON((1 1, 1 1, 1 1, 1 1))')) IS NULL",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((empty, flat), (true, false));
    Ok(())
}

#[test]
fn a_changed_definition_takes_a_new_name() {
    assert_eq!(
        (
            MARKER_RULE,
            format!("{:x}", Sha256::digest(MARKER_POINT_MACRO)).as_str()
        ),
        (
            "largest-inscribed-circle-1",
            "60d46c7eea9df13d01314dd80f74a76a5c497d4bd135f74f0cf2ab4a38d56eba"
        ),
        "stored points stay as they are until MARKER_RULE changes with the definition"
    );
}

/// The digest is the served boundary's, so the two tables' rows are compared by it.
#[test]
fn every_place_that_stands_is_built_with_the_boundary_s_digest_and_no_point_yet(
) -> anyhow::Result<()> {
    let connection = spatial()?;
    // One the edition draws and one it still draws under its former number; no place holds the rest.
    connection.execute_batch(&crate::place_door::test_places(&[
        ("pl-1", "9999910100", &["9999910100100010000"]),
        (
            "pl-2",
            "9999910200",
            &["9999910300100030000", "9999910200100030000"],
        ),
    ]))?;
    connection.execute_batch(
        "CREATE TABLE silver_parcel_boundary (pnu VARCHAR, geometry_wkb BLOB,
           geometry_checksum_sha256 VARCHAR, source_snapshot_id VARCHAR, valid_to_utc TIMESTAMP);
         INSERT INTO silver_parcel_boundary VALUES
           ('9999910100100010000', '\\x01'::BLOB, 'aa', 'edition-b', NULL),
           ('9999910100100020000', '\\x02'::BLOB, 'bb', 'edition-b', TIMESTAMP '2099-01-01'),
           ('9999910200100030000', '\\x03'::BLOB, 'cc', 'edition-b', NULL),
           ('9999920200100020000', '\\x04'::BLOB, 'dd', 'edition-a', NULL);",
    )?;
    crate::kind_versions_stage::read_for_test(&PARCEL_MARKERS, &connection, "edition-b", "")?;
    load_ranged(
        &PARCEL_MARKERS,
        &connection,
        &Source::Local,
        "edition-b",
        "(place_unit >= '99')",
    )?;
    crate::kind_versions_parts::build_in_parts(
        &PARCEL_MARKERS,
        &connection,
        true,
        "42",
        "2099-01-01T00:00:00Z",
    )?;
    let rows = connection
        .prepare(
            "SELECT place_id, place_unit, pnu, row_digest FROM built \
             WHERE marker_rule = ? AND marker_lon IS NULL AND marker_lat IS NULL ORDER BY place_id",
        )?
        .query_map([MARKER_RULE], |row| {
            Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
        })?
        .collect::<Result<Vec<[String; 4]>, _>>()?;
    let row = |place: &str, unit: &str, pnu: &str, shape: &str| {
        [
            place.to_owned(),
            unit.to_owned(),
            pnu.to_owned(),
            row_digest(pnu, shape, "source"),
        ]
    };
    assert_eq!(
        rows,
        [
            row("pl-1", "9999910100", "9999910100100010000", "aa"),
            row("pl-2", "9999910200", "9999910300100030000", "cc"),
        ]
    );
    assert!(PARCEL_MARKERS.build(&connection, true, "1'", "x").is_err());
    Ok(())
}
