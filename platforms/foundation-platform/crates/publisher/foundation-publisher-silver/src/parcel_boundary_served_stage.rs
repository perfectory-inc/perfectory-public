//! The served parcel boundaries in `DuckDB` inside the publisher.
//!
//! It runs on the shared Gold versions driver.
//!
//! The shape of each place that stands today ([`ServedBoundaries`], `parcel_shape`), a row a place
//! and the number it shows a label of the row: parcel geometry takes no staff edits, so every row is
//! an edition's, as the source holds it. This module also holds the bake handoff's line and the row
//! digest.

use std::{collections::BTreeMap, fmt::Write as _, time::Instant};

use anyhow::ensure;
use duckdb::Connection;
use sha2::{Digest, Sha256};

use crate::input_source::Source;
use crate::kind_versions_stage::{elapsed, fill, is_plain, KindVersionsStage, RangedRead, RowSet};
use crate::parcel_shape;

/// The unit the tiles serve the parcels as.
pub const UNIT: &str = "parcels";
/// The parcels' one CRS (the Silver and served contracts declare it).
pub const GEOMETRY_SRID: i32 = 4326;

/// One bake handoff line without its newline, byte for byte as `served_gold_common.bake_handoff_line`
/// writes it for parcels: sorted keys, no spaces, the WKB as lowercase hex, no properties.
#[must_use]
pub fn handoff_line(feature_id: &str, geometry_wkb: &[u8], origin: &str) -> String {
    let mut hex = String::with_capacity(geometry_wkb.len() * 2);
    for byte in geometry_wkb {
        let _ = write!(hex, "{byte:02x}");
    }
    format!(
        "{{\"feature_id\":{},\"geometry_srid\":{GEOMETRY_SRID},\"geometry_wkb_hex\":\"{hex}\",\"origin\":{},\"properties\":{{}}}}",
        serde_json::Value::from(feature_id),
        serde_json::Value::from(origin),
    )
}

/// A served row's content digest: the PNU, the geometry's checksum, the CRS and the origin.
///
/// Not the edition or the stamps, so a new edition appends only the parcels whose geometry moved. A
/// place that takes another number is one more row of it, the number a reader shows with it.
#[must_use]
pub fn row_digest(pnu: &str, geometry_checksum_sha256: &str, origin: &str) -> String {
    let mut digest = Sha256::new();
    for part in [
        pnu,
        geometry_checksum_sha256,
        &GEOMETRY_SRID.to_string(),
        origin,
    ] {
        digest.update(part.as_bytes());
        digest.update([0x1f]);
    }
    format!("{:x}", digest.finalize())
}

/// The `DuckDB` expression of [`row_digest`] over a row's columns.
pub const ROW_DIGEST_SQL: &str = "sha256(pnu || chr(31) || geometry_checksum_sha256 || chr(31) || \
     CAST(geometry_srid AS VARCHAR) || chr(31) || origin || chr(31))";

/// The cadastral editions the boundaries are served from.
pub const PARCEL_SOURCE: &str = crate::parcel_shape::PARCEL_SOURCE.as_str();
/// A 시도's shapes, read by its ranges (never spooled: 39,861,511 geometries).
const EDITION_ROWS: &str = "edition_rows";

/// `built`: the versions table's content columns.
const BUILT_TABLE: &str = "CREATE OR REPLACE TABLE built (pnu VARCHAR, place_id VARCHAR, \
    place_unit VARCHAR, geometry_wkb BLOB, geometry_srid INTEGER, \
    geometry_checksum_sha256 VARCHAR, origin VARCHAR, \
    source_snapshot_id VARCHAR, silver_iceberg_snapshot_id VARCHAR, \
    edits_through_change_seq BIGINT, published_at_utc TIMESTAMP, row_digest VARCHAR);";

/// The served rows of the loaded part into `built`: the parcels' shapes, each from the source and no
/// edit through (`edits_through_change_seq` 0).
const BUILD_SQL: &str = "INSERT INTO built \
    SELECT pnu, place_id, place_unit, geometry_wkb, geometry_srid, geometry_checksum_sha256, origin, \
      source_snapshot_id, '@silver@' AS silver_iceberg_snapshot_id, CAST(0 AS BIGINT) AS edits_through_change_seq, \
      CAST('@published@' AS TIMESTAMP) AS published_at_utc, @digest@ AS row_digest \
    FROM (SELECT pnu, place_id, place_unit, geometry_wkb, CAST(@srid@ AS INTEGER) AS geometry_srid, \
            geometry_checksum_sha256, 'source' AS origin, source_snapshot_id \
          FROM edition_rows) \
    WHERE @targeted@";

/// The served parcel boundaries as the shared driver builds them.
///
/// `kind_versions_build` `BOUNDARY_SERVED_BUILD`: the shapes read a 시도 at a time by its key ranges,
/// and each 시군구 built from them. A moved edition or parcels pin builds every place, a moved place
/// table the places it moved.
#[derive(Clone, Copy, Debug)]
pub struct ServedBoundaries;

/// The one served boundary lane.
pub const SERVED_BOUNDARIES: ServedBoundaries = ServedBoundaries;

impl KindVersionsStage for ServedBoundaries {
    fn section_column(&self) -> &'static str {
        "geometry_wkb"
    }

    fn by_place(&self) -> bool {
        true
    }

    fn carries_place_id(&self) -> bool {
        true
    }

    fn inputs(&self) -> Vec<&'static str> {
        parcel_shape::INPUTS
            .map(lakehouse_domain::TableName::as_str)
            .to_vec()
    }

    // The edition is read by its ranges, not compared: any move of it builds every place.
    fn whole_table_inputs(&self) -> Vec<&'static str> {
        vec![PARCEL_SOURCE]
    }

    fn row_sets(&self) -> Vec<RowSet> {
        Vec::new()
    }

    fn ranged_reads(&self) -> Vec<RangedRead> {
        vec![RangedRead {
            name: EDITION_ROWS,
            input: PARCEL_SOURCE,
            query: parcel_shape::shapes_template,
        }]
    }

    // The base side is compared by its places alone: a shape has no spool to compare.
    fn spool_more(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        edition: &str,
        suffix: &str,
        dir_text: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        if !suffix.is_empty() {
            return Ok(BTreeMap::new());
        }
        let at = Instant::now();
        parcel_shape::leave_elsewhere(connection, source, edition, dir_text)?;
        Ok(BTreeMap::from([(PARCEL_SOURCE.to_owned(), elapsed(at))]))
    }

    fn load_more(
        &self,
        connection: &Connection,
        _read: &dyn Fn(&str) -> Option<String>,
        suffix: &str,
    ) -> anyhow::Result<u64> {
        parcel_shape::leave_shown_sidos(connection, &format!("served{suffix}"))?;
        Ok(0)
    }

    // The Spark job tags no build and records no edition: its source rows carry it.
    fn replaced_edition_sql(&self) -> Option<&'static str> {
        Some(
            "SELECT string_agg(DISTINCT CAST(source_snapshot_id AS VARCHAR), ',') FROM @rows@ \
             WHERE origin = 'source'",
        )
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        connection.execute_batch(BUILT_TABLE)?;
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
                ("silver", source_snapshot_id),
                ("published", published_at_utc),
                ("digest", ROW_DIGEST_SQL),
                ("srid", &GEOMETRY_SRID.to_string()),
                ("targeted", targeted),
            ],
        ))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
