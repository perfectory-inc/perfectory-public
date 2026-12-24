//! The edges of the industrial complexes' boundaries, in the data API's copy.
//!
//! The service asks which complex a point lies in by the even-odd rule over these edges: plain SQL, so it needs no
//! geometry library, and a sorted table reads only the few row groups at the point's latitude.

use anyhow::Context as _;
use foundation_publisher_core::wkb_polygons::polygons;
use foundation_publisher_silver::duckdb::{params, Connection};
use foundation_publisher_silver::duckdb_parquet_stage::{table_at, with_contract_columns};
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};

use super::{table_contract, ComplexCopy};

/// `target`: every edge of every current boundary at `head`. A complex drawn by its parts (반월특수지역, 구미) has no
/// boundary of its own, only theirs, so a part's counts as a complex's does.
pub(super) fn write(
    connection: &Connection,
    copy: &ComplexCopy,
    head: i64,
    target: &str,
) -> anyhow::Result<()> {
    let contract = table_contract(&copy.shapes)?;
    let pinned = table_at(
        &copy.shapes,
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    let source = with_contract_columns(connection, contract, &pinned)?;
    let current = contract
        .current_rows_sql_template()
        .with_context(|| format!("{} keeps no versions per key", copy.shapes))?
        .replace(
            CURRENT_ROWS_COLUMNS,
            "complex_id, geometry_wkb, geometry_srid",
        )
        .replace(CURRENT_ROWS_SOURCE, &source)
        .replace(CURRENT_ROWS_FILTER, "TRUE");
    let shapes = connection
        .prepare(&format!(
            "SELECT complex_id, CAST(ST_AsWKB(ST_Transform(ST_GeomFromWKB(geometry_wkb), \
               'EPSG:' || CAST(geometry_srid AS VARCHAR), 'EPSG:4326', true)) AS BLOB) \
             FROM ({current})"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<(String, Vec<u8>)>, _>>()?;
    write_edges(connection, target, &shapes)
}

/// `target`: each edge of `shapes` (a complex and its WGS 84 WKB) from its south end to its north end, by latitude.
/// A level edge is left out: the rule never counts one.
pub(super) fn write_edges(
    connection: &Connection,
    target: &str,
    shapes: &[(String, Vec<u8>)],
) -> anyhow::Result<()> {
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE complex_edge_rows \
           (complex_id VARCHAR, x1 DOUBLE, y1 DOUBLE, x2 DOUBLE, y2 DOUBLE);",
    )?;
    let mut rows = connection.appender("complex_edge_rows")?;
    for (complex_id, wkb) in shapes {
        let shape = polygons(wkb).with_context(|| format!("the boundary of {complex_id}"))?;
        for ring in shape.iter().flatten() {
            for ends in ring.windows(2) {
                let (from, to) = (centimetre(ends[0]), centimetre(ends[1]));
                let (south, north) = if from.1 < to.1 {
                    (from, to)
                } else {
                    (to, from)
                };
                if south.1 < north.1 {
                    rows.append_row(params![complex_id, south.0, south.1, north.0, north.1])?;
                }
            }
        }
    }
    rows.flush()?;
    drop(rows);
    connection.execute_batch(&format!(
        "CREATE TABLE {target} AS SELECT * FROM complex_edge_rows ORDER BY floor(y1 * 50), complex_id; \
         DROP TABLE complex_edge_rows;"
    ))?;
    Ok(())
}

/// Seven decimals, about a centimetre: whole doubles take twice the room in the copy every task downloads. Every
/// edge's end is rounded alike, so a ring stays closed.
fn centimetre((lon, lat): (f64, f64)) -> (f64, f64) {
    let round = |degrees: f64| (degrees * 1e7).round() / 1e7;
    (round(lon), round(lat))
}
