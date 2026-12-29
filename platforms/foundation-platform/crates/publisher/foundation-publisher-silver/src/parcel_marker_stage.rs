//! Where each parcel's marker stands on the map, `gold.parcel_marker`, in `DuckDB`.
//!
//! One row per place: the point and the digest of the boundary it was worked out from, so a
//! reader takes sixteen bytes and not a shape. It runs on the shared Gold versions driver and reads
//! the same shapes by the same ranges as the served boundaries
//! ([`SERVED_BOUNDARIES`]); its `row_digest` is theirs. A point is worked out only for the rows a
//! commit appends: a parcel whose boundary stays keeps the point it has, and one the table does not
//! hold is worked out whether or not its boundary moved.

use std::collections::BTreeMap;

use anyhow::ensure;
use duckdb::Connection;
use lakehouse_domain::GOLD_PARCEL_MARKER;

use crate::input_source::Source;
use crate::kind_versions_stage::{fill, is_plain, KindVersionsStage, RangedRead, RowSet};
use crate::parcel_boundary_served_stage::{GEOMETRY_SRID, ROW_DIGEST_SQL, SERVED_BOUNDARIES};
use crate::silver_changes::AppendedColumns;

/// The table the build appends to.
pub const TABLE: lakehouse_domain::TableName = GOLD_PARCEL_MARKER.table_name;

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

/// The name of [`MARKER_POINT_MACRO`]'s rule, kept beside each point: a point under another name is
/// worked out again, so a definition that moves points takes a new name.
const MARKER_RULE: &str = "largest-inscribed-circle-1";

/// `built`: the table's content columns, and the shape the point is worked out from.
const BUILT_TABLE: &str = "CREATE OR REPLACE TABLE built (pnu VARCHAR, place_id VARCHAR, \
    place_unit VARCHAR, marker_lon DOUBLE, marker_lat DOUBLE, marker_rule VARCHAR, \
    row_digest VARCHAR, source_snapshot_id VARCHAR, \
    published_at_utc VARCHAR, geometry_wkb BLOB);";

/// The shapes of the loaded part into `built`, their points not worked out yet.
const BUILD_SQL: &str = "INSERT INTO built \
    SELECT pnu, place_id, place_unit, NULL, NULL, '@rule@', @digest@, '@source_snapshot_id@', \
      '@published_at_utc@', geometry_wkb \
    FROM (SELECT pnu, place_id, place_unit, geometry_wkb, geometry_checksum_sha256, 'source' AS origin, \
            CAST(@srid@ AS INTEGER) AS geometry_srid \
          FROM edition_rows) \
    WHERE @targeted@";

/// The point of a row the commit appends.
const POINT: AppendedColumns = AppendedColumns {
    rule: "marker_rule",
    values: &[
        (
            "marker_lon",
            "ST_X(marker_point(ST_GeomFromWKB(b.geometry_wkb)))",
        ),
        (
            "marker_lat",
            "ST_Y(marker_point(ST_GeomFromWKB(b.geometry_wkb)))",
        ),
    ],
};

/// The parcels' marker points.
#[derive(Clone, Copy, Debug)]
pub struct ParcelMarkers;

/// The one stage of the parcels' marker points.
pub const PARCEL_MARKERS: ParcelMarkers = ParcelMarkers;

impl KindVersionsStage for ParcelMarkers {
    fn section_column(&self) -> &'static str {
        "row_digest"
    }

    fn by_place(&self) -> bool {
        SERVED_BOUNDARIES.by_place()
    }

    fn carries_place_id(&self) -> bool {
        SERVED_BOUNDARIES.carries_place_id()
    }

    fn inputs(&self) -> Vec<&'static str> {
        SERVED_BOUNDARIES.inputs()
    }

    fn whole_table_inputs(&self) -> Vec<&'static str> {
        SERVED_BOUNDARIES.whole_table_inputs()
    }

    fn row_sets(&self) -> Vec<RowSet> {
        Vec::new()
    }

    fn ranged_reads(&self) -> Vec<RangedRead> {
        SERVED_BOUNDARIES.ranged_reads()
    }

    fn spool_more(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        edition: &str,
        suffix: &str,
        dir_text: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        SERVED_BOUNDARIES.spool_more(connection, source, edition, suffix, dir_text)
    }

    fn load_more(
        &self,
        connection: &Connection,
        read: &dyn Fn(&str) -> Option<String>,
        suffix: &str,
    ) -> anyhow::Result<u64> {
        SERVED_BOUNDARIES.load_more(connection, read, suffix)
    }

    fn appended_columns(&self) -> Option<AppendedColumns> {
        Some(POINT)
    }

    fn same_rows_as(&self) -> Option<&'static str> {
        Some("gold.parcel_boundary")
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
            "place_id IN (SELECT place_id FROM targets)"
        };
        connection.execute_batch(&fill(
            BUILD_SQL,
            &[
                ("rule", MARKER_RULE),
                ("digest", ROW_DIGEST_SQL),
                ("source_snapshot_id", source_snapshot_id),
                ("published_at_utc", published_at_utc),
                ("srid", &GEOMETRY_SRID.to_string()),
                ("targeted", targeted),
            ],
        ))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
