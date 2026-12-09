//! The shared areas the geometry step reads (rules v3, root ADR-0113 2026-12-09 addendum).
//!
//! `derive.sql` names the candidate pairs (`overlap_candidates`: a vanished parcel and a later one
//! whose bounding boxes meet) and their shapes (`shape_old`, `shape_new`: `geometry_wkb` per row,
//! every row of a parcel one of its parts). The publisher's `DuckDB` loads no spatial extension in
//! tests, so the areas are measured here, with georust's `geo` (the boolean operations of
//! `i_overlay`), into `shape_overlaps`. The shapes are longitude and latitude (`geometry_srid`
//! 4326); the step reads only ratios of areas, which a parcel's few hundred metres do not distort.

use std::collections::HashMap;

use anyhow::{bail, Context};
use duckdb::{params, Connection};
use geo::{unary_union, Area, BooleanOps, Geometry, MultiPolygon, Polygon};
use geo_traits::to_geo::ToGeoGeometry;

/// Which candidate pairs to measure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Measured {
    /// Every candidate: the derivation.
    All,
    /// The candidates of the vanished parcels an official link names: the calibration.
    OfficiallyLinked,
}

/// One parcel's polygons from its WKB.
fn polygons(bytes: &[u8]) -> anyhow::Result<Vec<Polygon<f64>>> {
    let geometry = wkb::reader::read_wkb(bytes)?.try_to_geometry();
    match geometry {
        Some(Geometry::Polygon(polygon)) => Ok(vec![polygon]),
        Some(Geometry::MultiPolygon(multi)) => Ok(multi.0),
        _ => bail!("not a polygon or a multipolygon"),
    }
}

/// The shapes of the parcels `table` holds that `measured_candidates` names in `column`: one
/// multipolygon per PNU, its rows' parts unioned (the same part twice counts once).
fn shapes(
    connection: &Connection,
    table: &str,
    column: &str,
) -> anyhow::Result<HashMap<String, MultiPolygon<f64>>> {
    let mut parts: HashMap<String, Vec<Polygon<f64>>> = HashMap::new();
    let mut statement = connection.prepare(&format!(
        "SELECT DISTINCT pnu, wkb FROM {table} WHERE pnu IN (SELECT {column} FROM measured_candidates)"
    ))?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let pnu: String = row.get(0)?;
        let bytes: Vec<u8> = row.get(1)?;
        let polygons = polygons(&bytes).with_context(|| format!("{pnu}'s shape in {table}"))?;
        parts.entry(pnu).or_default().extend(polygons);
    }
    Ok(parts
        .into_iter()
        .map(|(pnu, polygons)| {
            let shape = if polygons.len() == 1 {
                MultiPolygon::new(polygons)
            } else {
                unary_union(&polygons)
            };
            (pnu, shape)
        })
        .collect())
}

/// Measures the candidate pairs `which` names into `shape_overlaps` (the earlier parcel's area, the
/// later one's, and the area they share). A pair either side of which has no shape is not measured.
///
/// # Errors
/// When a shape is not a polygon WKB or `DuckDB` fails.
pub(super) fn measure(connection: &Connection, which: Measured) -> anyhow::Result<()> {
    let filter = match which {
        Measured::All => "",
        Measured::OfficiallyLinked => {
            " WHERE old_pnu IN (SELECT predecessor_pnu FROM official_links)"
        }
    };
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE measured_candidates AS SELECT old_pnu, new_pnu FROM overlap_candidates{filter};"
    ))?;
    let old = shapes(connection, "shape_old", "old_pnu")?;
    let new = shapes(connection, "shape_new", "new_pnu")?;
    let pairs = connection
        .prepare("SELECT old_pnu, new_pnu FROM measured_candidates ORDER BY old_pnu, new_pnu")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut appender = connection.appender("shape_overlaps")?;
    for (old_pnu, new_pnu) in pairs {
        let (Some(earlier), Some(later)) = (old.get(&old_pnu), new.get(&new_pnu)) else {
            continue;
        };
        let shared = earlier.intersection(later).unsigned_area();
        appender.append_row(params![
            old_pnu,
            new_pnu,
            earlier.unsigned_area(),
            later.unsigned_area(),
            shared
        ])?;
    }
    appender.flush()?;
    Ok(())
}
