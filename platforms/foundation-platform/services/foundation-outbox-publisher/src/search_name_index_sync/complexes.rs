//! The edges of the industrial complexes' boundaries and the 법정동 the complexes are in, in the data API's copy.
//!
//! The service asks which complex a point lies in by the even-odd rule over these edges: plain SQL, so it needs no
//! geometry library, and a sorted table reads only the few row groups at the point's latitude.

use anyhow::Context as _;
use foundation_publisher_core::wkb_polygons::polygons;
use foundation_publisher_silver::duckdb::{params, Connection};
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};

use crate::{
    gold_versions_support::contract as table_contract, search_index_contract::ComplexCopy,
};

/// The 법정동 of each complex, from its boundary, else its address, the road addresses, its parts and the registered
/// factories.
const REGIONS_SQL: &str = include_str!("complex_regions.sql");

/// The copy's two tables of complexes in the database `into`, each table read through the reference `source` gives: the
/// edges of every current boundary, and the 법정동 each complex is in (`codes`: the code-current table's rows; `parcels`
/// and `roads`: the copy's parcels and road addresses). A complex drawn by its parts (반월특수지역, 구미) has no boundary
/// of its own, only theirs, so a part's counts as a complex's does.
pub(super) fn write(
    connection: &Connection,
    copy: &ComplexCopy,
    source: &dyn Fn(&str) -> anyhow::Result<String>,
    codes: &str,
    [parcels, roads]: [&str; 2],
    into: &str,
) -> anyhow::Result<()> {
    shapes_into(connection, copy, &source(&copy.shapes)?)?;
    edges_into(connection, &format!("{into}.{}", copy.table))?;
    let regions = format!("{into}.{}", copy.regions_table);
    regions_into(connection, copy, source, codes, [parcels, roads], &regions)?;
    connection.execute_batch("DROP TABLE complex_shapes;")?;
    Ok(())
}

/// `target`: the edges of the boundaries [`shapes_into`] left ([`write_edges`]).
pub(super) fn edges_into(connection: &Connection, target: &str) -> anyhow::Result<()> {
    let shapes = connection
        .prepare("SELECT complex_id, wkb FROM complex_shapes")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<(String, Vec<u8>)>, _>>()?;
    write_edges(connection, target, &shapes)
}

/// `target`: the 법정동 of each complex, from the boundaries [`shapes_into`] left and the tables of [`write`].
pub(super) fn regions_into(
    connection: &Connection,
    copy: &ComplexCopy,
    source: &dyn Fn(&str) -> anyhow::Result<String>,
    codes: &str,
    [parcels, roads]: [&str; 2],
    target: &str,
) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE complex_inside AS \
           WITH inside AS ( \
             SELECT s.complex_id, left(p.pnu, 10) AS code, count(*) AS parcels \
             FROM (SELECT complex_id, ST_GeomFromWKB(wkb) AS shape FROM complex_shapes) s \
             JOIN {parcels} p ON ST_Contains(s.shape, ST_Point(p.lon, p.lat)) GROUP BY ALL), \
           dongs AS (SELECT left(pnu, 10) AS code, count(*) AS dong_parcels FROM {parcels} GROUP BY ALL) \
           SELECT * FROM inside JOIN dongs USING (code);"
    ))?;
    let complexes = newest_rows(
        &copy.profiles,
        &source(&copy.profiles)?,
        &[
            "complex_id",
            "name",
            "address_text",
            "sigungu_code",
            "official_complex_code",
            "parent_official_complex_code",
        ],
    )?;
    let dongs = newest_rows(
        &copy.dongs,
        &source(&copy.dongs)?,
        &[
            "region_cd",
            "full_name",
            "status",
            "created_date",
            "abolished_date",
        ],
    )?;
    let factories = newest_rows(
        &copy.factories,
        &source(&copy.factories)?,
        &["complex_name", "legal_dong_code"],
    )?;
    write_regions(
        connection,
        target,
        [
            "SELECT * FROM complex_inside",
            &complexes,
            &dongs,
            codes,
            &factories,
            roads,
        ],
    )?;
    connection.execute_batch("DROP TABLE complex_inside;")?;
    Ok(())
}

/// Leaves `complex_shapes` (`complex_id`, `wkb`): the current boundaries, read from `source`, in WGS 84.
pub fn shapes_into(
    connection: &Connection,
    copy: &ComplexCopy,
    source: &str,
) -> anyhow::Result<()> {
    let shapes_now = newest_rows(
        &copy.shapes,
        source,
        &["complex_id", "geometry_wkb", "geometry_srid"],
    )?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE complex_shapes AS \
           SELECT complex_id, CAST(ST_AsWKB(ST_Transform(ST_GeomFromWKB(geometry_wkb), \
             'EPSG:' || CAST(geometry_srid AS VARCHAR), 'EPSG:4326', true)) AS BLOB) AS wkb \
           FROM ({shapes_now});"
    ))?;
    Ok(())
}

/// The rows of `table` (read from `source`) in force: each key's newest, or its newest edition's.
pub(super) fn newest_rows(table: &str, source: &str, columns: &[&str]) -> anyhow::Result<String> {
    let contract = table_contract(table)?;
    contract
        .newest_edition_sql(source, columns, "TRUE")
        .or_else(|| {
            Some(
                contract
                    .current_rows_sql_template()?
                    .replace(CURRENT_ROWS_COLUMNS, &columns.join(", "))
                    .replace(CURRENT_ROWS_SOURCE, source)
                    .replace(CURRENT_ROWS_FILTER, "TRUE"),
            )
        })
        .with_context(|| format!("{table} keeps neither versions per key nor editions"))
}

/// `target`: the 법정동 of each complex (`complex_regions.sql`), from the queries of the parcels inside, the complexes,
/// the 법정동 names, the codes in force, the registered factories and the road addresses.
pub(super) fn write_regions(
    connection: &Connection,
    target: &str,
    [inside, complexes, dongs, codes, factories, roads]: [&str; 6],
) -> anyhow::Result<()> {
    let sql = [
        ("@target@", target),
        ("@inside@", inside),
        ("@complexes@", complexes),
        ("@dongs@", dongs),
        ("@codes@", codes),
        ("@factories@", factories),
        ("@roads@", roads),
    ]
    .iter()
    .fold(REGIONS_SQL.to_owned(), |sql, (name, value)| {
        sql.replace(name, value)
    });
    connection.execute_batch(&sql)?;
    Ok(())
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
