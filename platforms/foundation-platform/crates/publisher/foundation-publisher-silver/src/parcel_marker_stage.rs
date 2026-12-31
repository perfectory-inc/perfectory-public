//! Where each parcel's marker stands on the map, `gold.parcel_marker`, in `DuckDB`.
//!
//! One row per place: a point, so a reader takes sixteen bytes and not a shape. It is worked out of the place's row of
//! `gold.parcel_boundary`, on the shared Gold versions driver: a run works out the points of the places whose boundary
//! another commit wrote or whose number changed, and of no other. A new version of this code works out every point again,
//! and the commit appends the ones that moved.

use anyhow::ensure;
use duckdb::Connection;
use lakehouse_domain::{GOLD_PARCEL_BOUNDARY, GOLD_PARCEL_MARKER};

use crate::kind_versions_stage::{fill, is_plain, KindVersionsStage, RangedRead, RowSet};
use crate::place_door::{CODES_SOURCE, NUMBERS_SOURCE};
use crate::place_id_join::PLACES_SOURCE;

/// The table the build appends to.
pub const TABLE: lakehouse_domain::TableName = GOLD_PARCEL_MARKER.table_name;

/// The shapes the points are worked out of.
const BOUNDARIES: &str = GOLD_PARCEL_BOUNDARY.table_name.as_str();

/// Defines `marker_point(shape)`: the centre of the largest circle inside the shape (the pole of
/// inaccessibility, polylabel's rule), NULL for an empty one.
///
/// The centroid of an L-shaped, curved or ringed parcel can lie outside it, on the neighbour's land:
/// it did for 137 of 2,720 parcels of one map tile (2026-12-22). The connection holds the `spatial`
/// extension. The circle is found to a hundredth of the shape's larger side: the search starts at a
/// point inside, so a coarser answer is still inside, and it took half the time of the default, a
/// thousandth (60,000 shapes, 2026-12-22).
pub(crate) const MARKER_POINT_MACRO: &str = "CREATE OR REPLACE TEMP MACRO marker_point(shape) AS \
    CASE WHEN ST_IsEmpty(shape) THEN NULL ELSE ST_MaximumInscribedCircle(shape, \
    0.01 * greatest(ST_XMax(shape) - ST_XMin(shape), ST_YMax(shape) - ST_YMin(shape))).center END;";

/// `built`: the table's columns, as the driver's diff compares them.
const BUILT_TABLE: &str = "CREATE OR REPLACE TABLE built (pnu VARCHAR, place_id VARCHAR, \
    place_unit VARCHAR, marker_lon DOUBLE, marker_lat DOUBLE, source_snapshot_id VARCHAR, \
    published_at_utc VARCHAR);";

/// The points of the shapes a 시도's load reads. They are worked out in that read, over every row group at once, so no
/// shape is kept: a part of the build is a row group or two, too few for the cores.
const POINTS_SQL: &str =
    "SELECT place_id, place_unit, ST_X(point) AS marker_lon, ST_Y(point) AS marker_lat \
    FROM (SELECT place_id, place_unit, marker_point(ST_GeomFromWKB(geometry_wkb)) AS point \
          FROM @table@ WHERE @range@)";

/// The points of the loaded part into `built`, each under the number its place shows.
const BUILD_SQL: &str = "INSERT INTO built \
    SELECT s.pnu, s.place_id, s.place_unit, p.marker_lon, p.marker_lat, '@source_snapshot_id@', '@published_at_utc@' \
    FROM points p JOIN served s ON s.place_id = p.place_id \
    WHERE @targeted@";

/// The parcels' marker points.
#[derive(Clone, Copy, Debug)]
pub struct ParcelMarkers;

/// The one stage of the parcels' marker points.
pub const PARCEL_MARKERS: ParcelMarkers = ParcelMarkers;

impl KindVersionsStage for ParcelMarkers {
    // A place with an empty shape has a row and no point.
    fn section_column(&self) -> &'static str {
        "pnu"
    }

    fn inputs(&self) -> Vec<&'static str> {
        vec![
            PLACES_SOURCE.as_str(),
            NUMBERS_SOURCE.as_str(),
            CODES_SOURCE.as_str(),
            BOUNDARIES,
        ]
    }

    /// Which commit wrote each place's boundary: what a partial run finds the changed ones by, no shape read. The
    /// number starts again when the table is built anew, so the hour the row was built stands beside it.
    fn row_sets(&self) -> Vec<RowSet> {
        let columns = ["version_seq", "published_at_utc"];
        vec![RowSet {
            name: "boundary_versions",
            source: BOUNDARIES,
            reads: columns.to_vec(),
            columns: columns
                .map(|column| (format!("m.{column}"), column))
                .to_vec(),
            prepared: None,
            distinct: false,
        }]
    }

    fn ranged_reads(&self) -> Vec<RangedRead> {
        vec![RangedRead {
            name: "points",
            input: BOUNDARIES,
            query: || Ok(POINTS_SQL.to_owned()),
        }]
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        connection.execute_batch(BUILT_TABLE)?;
        connection.execute_batch(MARKER_POINT_MACRO)?;
        Ok(())
    }

    fn build(
        &self,
        connection: &Connection,
        all: bool,
        source_snapshot_id: &str,
        published_at_utc: &str,
    ) -> anyhow::Result<()> {
        ensure!(
            is_plain(source_snapshot_id) && is_plain(published_at_utc),
            "the stamps {source_snapshot_id:?} and {published_at_utc:?} are not plain ids"
        );
        let targeted = if all {
            "TRUE"
        } else {
            "s.place_id IN (SELECT place_id FROM targets)"
        };
        connection.execute_batch(&fill(
            BUILD_SQL,
            &[
                ("source_snapshot_id", source_snapshot_id),
                ("published_at_utc", published_at_utc),
                ("targeted", targeted),
            ],
        ))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
