use super::*;
use crate::input_source::Source;
use crate::kind_versions_parts::build_in_parts;
use crate::kind_versions_stage::{load_ranged, partial_for_test, read_for_test};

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

/// An L: its centroid lies outside it.
const L: &str = "POLYGON((0 0, 10 0, 10 1, 1 1, 1 10, 0 10, 0 0))";

#[test]
fn a_marker_stands_inside_a_shape_its_centroid_lies_outside_of() -> anyhow::Result<()> {
    // An L, a square ring around a hole, and an L two hundredths as wide as it is long.
    for shape in [
        L,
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

/// The boundaries of `places`, each with the commit that wrote its row: an L for every one.
fn boundaries(connection: &Connection, places: &[(&str, &str, &str, i64)]) -> anyhow::Result<()> {
    connection.execute_batch(
        "CREATE OR REPLACE TABLE gold_parcel_boundary (place_id VARCHAR, place_unit VARCHAR, pnu VARCHAR, \
           geometry_wkb BLOB, version_seq BIGINT, published_at_utc TIMESTAMP);",
    )?;
    for (place, unit, pnu, version) in places {
        connection.execute(
            &format!(
                "INSERT INTO gold_parcel_boundary VALUES (?, ?, ?, ST_AsWKB(ST_GeomFromText('{L}')), ?, \
                   TIMESTAMP '2099-01-01' + to_days(CAST(? AS INTEGER)))"
            ),
            duckdb::params![place, unit, pnu, version, version],
        )?;
    }
    Ok(())
}

/// The places: one, one that took another number since its boundary was built, and one no edition ever drew.
fn places(connection: &Connection) -> anyhow::Result<()> {
    Ok(connection.execute_batch(&crate::place_door::test_places(&[
        ("pl-1", "9999910100", &["9999910100100010000"]),
        (
            "pl-2",
            "9999910200",
            &["9999910300100030000", "9999910200100030000"],
        ),
        ("pl-3", "9999910200", &["9999910200100040000"]),
    ]))?)
}

/// Each built row's place, its unit, the number it shows and whether its point lies in the L.
fn built(connection: &Connection) -> anyhow::Result<Vec<(String, String, String, bool)>> {
    Ok(connection
        .prepare(&format!(
            "SELECT place_id, place_unit, pnu, \
               ST_Within(ST_Point(marker_lon, marker_lat), ST_GeomFromText('{L}')) FROM built ORDER BY place_id"
        ))?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?)
}

fn row(place: &str, unit: &str, pnu: &str) -> (String, String, String, bool) {
    (place.to_owned(), unit.to_owned(), pnu.to_owned(), true)
}

#[test]
fn every_place_with_a_boundary_has_its_point_under_the_number_it_shows() -> anyhow::Result<()> {
    let connection = spatial()?;
    places(&connection)?;
    // The last is of a place that stands no more.
    boundaries(
        &connection,
        &[
            ("pl-1", "9999910100", "9999910100100010000", 1),
            ("pl-2", "9999910200", "9999910200100030000", 1),
            ("gone", "9999920200", "9999920200100020000", 1),
        ],
    )?;
    read_for_test(&PARCEL_MARKERS, &connection, "edition-b", "")?;
    load_ranged(
        &PARCEL_MARKERS,
        &connection,
        &Source::Local,
        "edition-b",
        "(place_unit >= '99')",
    )?;
    build_in_parts(
        &PARCEL_MARKERS,
        &connection,
        true,
        "42",
        "2099-01-01T00:00:00Z",
    )?;
    assert_eq!(
        built(&connection)?,
        [
            row("pl-1", "9999910100", "9999910100100010000"),
            row("pl-2", "9999910200", "9999910300100030000"),
        ]
    );
    assert!(PARCEL_MARKERS.build(&connection, true, "1'", "x").is_err());
    Ok(())
}

#[test]
fn a_boundary_another_commit_wrote_names_its_place_and_no_other() -> anyhow::Result<()> {
    let connection = spatial()?;
    places(&connection)?;
    let at = |second: i64| {
        boundaries(
            &connection,
            &[
                ("pl-1", "9999910100", "9999910100100010000", 1),
                ("pl-2", "9999910200", "9999910300100030000", second),
            ],
        )
    };
    let (read, targets) = partial_for_test(
        &PARCEL_MARKERS,
        &connection,
        "edition-b",
        &[BOUNDARIES],
        &|| at(1),
        &|| at(2),
    )?;
    assert_eq!(
        (read.compared, targets),
        (vec!["boundary_versions".to_owned()], 1)
    );
    load_ranged(
        &PARCEL_MARKERS,
        &connection,
        &Source::Local,
        "edition-b",
        "(place_unit >= '99999') AND place_id IN (SELECT place_id FROM targets)",
    )?;
    build_in_parts(
        &PARCEL_MARKERS,
        &connection,
        false,
        "42",
        "2099-01-01T00:00:00Z",
    )?;
    assert_eq!(
        built(&connection)?,
        [row("pl-2", "9999910200", "9999910300100030000")]
    );
    Ok(())
}
