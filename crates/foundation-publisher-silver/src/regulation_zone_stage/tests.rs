//! The regulation zones rules on synthetic inputs (PNUs under `99999`, coordinates in a square of
//! 0.003° whose 3 × 3 parcels are 0.001° each), read and built as the shared driver does: an overlap
//! counts by area and never by a shared edge, a removed zone leaves, a key's tied rows are one zone with
//! the smallest words, the release date is the zone row's release, and a partial run rebuilds the
//! parcels a changed zone's box meets.

use duckdb::Connection;
use serde_json::Value;

use super::*;
use crate::kind_versions_stage::{build_in_parts, load_region, partial_for_test, spool};

const EDITION: &str = "synthetic__parcel-209906";
const RELEASE: &str = "vworldkr-land-use-zone:20991201";

/// A connection with the spatial extension, as the release loads it by path.
fn connection() -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
    Ok(connection)
}

/// The parcel of column `i` and row `j` of the grid.
fn pnu(i: u32, j: u32) -> String {
    format!("99999101001{i}{j}000000")
}

/// The south-west corner of the drawing, the repository's reserved synthetic coordinates
/// (tools/semgrep/rules/public-repository-safety.yml), and one drawing unit in degrees: the whole drawing is
/// 45 by 50 units, inside the reserved 0.001 degree square. Membership is by share, so the scale
/// does not change which zones a parcel lists.
const ORIGIN: (f64, f64) = (127.123, 36.123);
const UNIT: f64 = 0.000_02;

/// A rectangle given in drawing units.
fn square(west: f64, south: f64, east: f64, north: f64) -> String {
    let (x, y) = (
        |u: f64| u.mul_add(UNIT, ORIGIN.0),
        |u: f64| u.mul_add(UNIT, ORIGIN.1),
    );
    let (west, south, east, north) = (x(west), y(south), x(east), y(north));
    format!(
        "POLYGON(({west} {south}, {east} {south}, {east} {north}, {west} {north}, {west} {south}))"
    )
}

fn load(connection: &Connection) -> anyhow::Result<()> {
    connection.execute_batch(
        "CREATE TABLE silver_parcel_boundary (pnu VARCHAR, geometry_wkb BLOB, source_snapshot_id VARCHAR, \
           valid_to_utc TIMESTAMP); \
         CREATE TABLE silver_land_use_zone_area (layer_code VARCHAR, zone_feature_id VARCHAR, \
           layer_name VARCHAR, sigungu_code VARCHAR, zone_code VARCHAR, zone_name VARCHAR, \
           geometry_wkb BLOB, bbox_min_x DOUBLE, bbox_min_y DOUBLE, bbox_max_x DOUBLE, bbox_max_y DOUBLE, \
           geometry_checksum_sha256 VARCHAR, source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP, \
           row_state VARCHAR); \
         CREATE TABLE silver_legal_dong_code_change (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, \
           level VARCHAR, effective_date VARCHAR, source VARCHAR);",
    )?;
    for i in 0..3 {
        for j in 0..3 {
            let (west, south) = (
                f64::from(i).mul_add(10.0, 5.0),
                f64::from(j).mul_add(10.0, 10.0),
            );
            connection.execute(
                "INSERT INTO silver_parcel_boundary \
                 VALUES (?, ST_AsWKB(ST_GeomFromText(?)), ?, NULL)",
                duckdb::params![
                    pnu(i, j),
                    square(west, south, west + 10.0, south + 10.0),
                    EDITION
                ],
            )?;
        }
    }
    // A parcel only another edition holds, and that no longer stands, is not served.
    connection.execute(
        "INSERT INTO silver_parcel_boundary VALUES (?, ST_AsWKB(ST_GeomFromText(?)), 'other', NULL)",
        duckdb::params![
            "9999910100190000000",
            square(5.0, 10.0, 35.0, 40.0)
        ],
    )?;
    connection.execute_batch(
        "ALTER TABLE silver_parcel_boundary ADD COLUMN geometry_checksum_sha256 VARCHAR DEFAULT 'synthetic';",
    )?;
    let standing: Vec<String> = (0..9).map(|at| pnu(at / 3, at % 3)).collect();
    let standing: Vec<&str> = standing.iter().map(String::as_str).collect();
    connection.execute_batch(&crate::parcel_shape::test_places_with_codes(
        &standing,
        &["9999910100190000000"],
    ))?;
    // A: the whole first column. B: shares the grid's eastern edge only. C: a quarter of the four
    // parcels around the grid's centre, in two tied rows of one key (the smaller name is listed).
    // D: covered the corner parcel until its newest row removed it.
    zone(
        connection,
        "UQA100",
        "A",
        "N",
        &square(0.0, 0.0, 10.0, 50.0),
        RELEASE,
        None,
    )?;
    zone(
        connection,
        "UQA200",
        "B",
        "N",
        &square(35.0, 10.0, 45.0, 40.0),
        RELEASE,
        None,
    )?;
    zone(
        connection,
        "UQA300",
        "C",
        "Z",
        &square(20.0, 25.0, 30.0, 35.0),
        RELEASE,
        None,
    )?;
    zone(
        connection,
        "UQA300",
        "C",
        "Y",
        &square(20.0, 25.0, 21.0, 26.0),
        RELEASE,
        None,
    )?;
    let older = "vworldkr-land-use-zone:20991101";
    let corner = square(25.0, 30.0, 35.0, 40.0);
    zone(connection, "UQA400", "D", "N", &corner, older, None)?;
    zone(
        connection,
        "UQA400",
        "D",
        "N",
        &corner,
        RELEASE,
        Some("removed"),
    )?;
    Ok(())
}

fn zone(
    connection: &Connection,
    layer: &str,
    feature: &str,
    name: &str,
    wkt: &str,
    release: &str,
    state: Option<&str>,
) -> anyhow::Result<()> {
    connection.execute(
        "INSERT INTO silver_land_use_zone_area \
         SELECT ?, ?, '층', '99999', 'C1', ?, ST_AsWKB(g), ST_XMin(g), ST_YMin(g), ST_XMax(g), ST_YMax(g), \
           md5(?), ?, TIMESTAMP '2099-01-01', ? FROM (SELECT ST_GeomFromText(?) AS g)",
        duckdb::params![layer, feature, name, wkt, release, state, wkt],
    )?;
    Ok(())
}

/// The built rows: PNU, parsed document, total.
fn documents(connection: &Connection) -> anyhow::Result<Vec<(String, Value, i64)>> {
    let mut statement = connection
        .prepare("SELECT pnu, regulation_zones_json, zone_total FROM built ORDER BY pnu")?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(pnu, text, total)| Ok((pnu, serde_json::from_str(&text)?, total)))
        .collect()
}

fn ids(document: &Value) -> Vec<&str> {
    document["zones"]
        .as_array()
        .map(|zones| {
            zones
                .iter()
                .filter_map(|zone| zone["zone_id"].as_str())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_parcel_lists_the_zones_it_overlaps_by_area() -> anyhow::Result<()> {
    let connection = connection()?;
    load(&connection)?;
    let dir = tempfile::tempdir()?;
    let spooled = spool(
        &REGULATION_ZONES,
        &connection,
        &Source::Local,
        EDITION,
        "",
        dir.path(),
    )?;
    assert_eq!(spooled.served_parcels, 9);
    for input in [PARCEL_SOURCE, ZONE_SOURCE] {
        assert!(
            spooled.read_millis.contains_key(input.as_str()),
            "{input} is not timed"
        );
    }
    assert_eq!(
        load_region(&REGULATION_ZONES, &connection, dir.path(), "", "99")?,
        9
    );
    REGULATION_ZONES.create_built(&connection)?;
    build_in_parts(
        &REGULATION_ZONES,
        &connection,
        true,
        "123",
        "2099-01-01T00:00:00Z",
    )?;
    let rows = documents(&connection)?;
    let listed: Vec<(&str, Vec<&str>)> = rows
        .iter()
        .map(|(pnu, document, _)| (pnu.as_str(), ids(document)))
        .collect();
    let a = "UQA100:A:99999";
    let c = "UQA300:C:99999";
    assert_eq!(
        listed,
        vec![
            (pnu(0, 0).as_str(), vec![a]),
            (pnu(0, 1).as_str(), vec![a]),
            (pnu(0, 2).as_str(), vec![a]),
            (pnu(1, 1).as_str(), vec![c]),
            (pnu(1, 2).as_str(), vec![c]),
            (pnu(2, 1).as_str(), vec![c]),
            (pnu(2, 2).as_str(), vec![c]),
        ]
    );
    let (_, first, total) = &rows[3];
    assert_eq!(*total, 1);
    assert_eq!(
        first["zones"][0],
        serde_json::json!({
            "zone_id": c, "layer_code": "UQA300", "layer_name": "층", "zone_code": "C1",
            "zone_name": "Y", "release_date": "2099-12-01"
        })
    );
    Ok(())
}

#[test]
fn a_partial_run_rebuilds_the_parcels_a_changed_zone_meets() -> anyhow::Result<()> {
    let connection = connection()?;
    load(&connection)?;
    let rename = |name: &'static str| {
        let connection = &connection;
        move || -> anyhow::Result<()> {
            connection.execute(
                "UPDATE silver_land_use_zone_area SET zone_name = ? WHERE zone_feature_id = 'B'",
                [name],
            )?;
            Ok(())
        }
    };
    let (read, targets) = partial_for_test(
        &REGULATION_ZONES,
        &connection,
        EDITION,
        &[ZONE_SOURCE.as_str()],
        &rename("old"),
        &rename("N"),
    )?;
    // The zone's box touches the grid's eastern column: its three parcels, and no other.
    assert!(read.compared.iter().any(|name| name == "rz_parcels"));
    assert_eq!(targets, 3);
    let mut statement = connection.prepare("SELECT pnu FROM targets ORDER BY pnu")?;
    let named = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(named, vec![pnu(2, 0), pnu(2, 1), pnu(2, 2)]);
    Ok(())
}
