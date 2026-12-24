use sha2::{Digest, Sha256};

use super::*;
use crate::kind_versions_stage::load_ranged;
use crate::parcel_boundary_served_stage::row_digest;
use crate::parcel_nearby_stage::Source;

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
fn every_parcel_that_stands_is_built_with_the_boundary_s_digest_and_no_point_yet(
) -> anyhow::Result<()> {
    let connection = spatial()?;
    connection.execute_batch(&crate::parcel_shape::test_places_with_codes(
        &["9999910100100010000"],
        &["9999910100100020000", "9999920200100020000"],
    ))?;
    connection.execute_batch(
        "CREATE TABLE silver_parcel_boundary (pnu VARCHAR, geometry_wkb BLOB,
           geometry_checksum_sha256 VARCHAR, source_snapshot_id VARCHAR, valid_to_utc TIMESTAMP);
         INSERT INTO silver_parcel_boundary VALUES
           ('9999910100100010000', '\\x01'::BLOB, 'aa', 'edition-b', NULL),
           ('9999910100100020000', '\\x02'::BLOB, 'bb', 'edition-b', TIMESTAMP '2099-01-01'),
           ('9999920200100020000', '\\x04'::BLOB, 'dd', 'edition-a', NULL);
         CREATE TABLE silver_legal_dong_code_change (kind VARCHAR, old_code VARCHAR,
           new_code VARCHAR, level VARCHAR, effective_date VARCHAR, source VARCHAR);",
    )?;
    crate::kind_versions_stage::read_for_test(&PARCEL_MARKERS, &connection, "edition-b", "")?;
    load_ranged(
        &PARCEL_MARKERS,
        &connection,
        &Source::Local,
        "edition-b",
        "(pnu >= '99')",
    )?;
    crate::kind_versions_parts::build_in_parts(
        &PARCEL_MARKERS,
        &connection,
        true,
        "42",
        "2099-01-01T00:00:00Z",
    )?;
    let rows = connection
        .prepare("SELECT pnu, row_digest, marker_rule, marker_lon IS NULL FROM built")?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, bool>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        rows,
        [(
            "9999910100100010000".to_owned(),
            row_digest("9999910100100010000", "aa", "source"),
            MARKER_RULE.to_owned(),
            true
        )]
    );
    assert!(PARCEL_MARKERS.build(&connection, true, "1'", "x").is_err());
    Ok(())
}
