//! `silver.parcel_boundary` from an accepted cadastral edition, on `DuckDB`.
//!
//! Root ADR-0148, ADR-0559, ADR-0631.
//!
//! It was the hand-run Spark step `vworld_parcel_boundaries_handoff_to_silver.py` over the JSONL
//! the converter wrote (runbook `vworld-parcel-editions.md` §4). The converter's rows
//! (`vworld_cadastral_shapefile_silver_export::for_each_silver_row`) now go straight into the stage:
//! one collected ZIP into [`OBJECT_ROWS`], which the load adds to the pass of its 시도. Before the
//! pass commits, [`refusals`] counts what the Spark job refused a batch for; any refusal fails the
//! pass, nothing of it is written.
//!
//! What a load owes is read from the table, not from its commit records: [`loaded_regions`], the
//! 시도 an edition has rows of. The 202606 rows record their objects under short names (root
//! ADR-0068), so "objects the table does not record" would owe that whole edition again.

use std::collections::BTreeSet;

use anyhow::{ensure, Context};
use chrono::{DateTime, Utc};
use lakehouse_application::VWorldCadastralSilverParcelBoundaryRow;
use lakehouse_domain::LakehouseTableContract;

use crate::duckdb_parquet_stage::{create_contract_table, DuckDbParquetStage};

/// The table this load writes.
pub const TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_BOUNDARIES.table_name;
/// The stage table that holds one object's rows, in the table's columns.
pub const OBJECT_ROWS: &str = "pb_object";
/// The SRID every row is written in: the contract's gate `geometry_srid = 4326`, the converter's.
const GEOMETRY_SRID: i32 = 4326;
/// The WKB headers of a little-endian polygon and multipolygon, as hex.
const POLYGONAL_WKB: [&str; 2] = ["0103000000", "0106000000"];

fn literal(text: &str) -> anyhow::Result<&str> {
    ensure!(!text.contains('\''), "{text:?} holds a quote");
    Ok(text)
}

/// Puts the rows of one object in [`OBJECT_ROWS`] with its lineage; how many.
///
/// [`OBJECT_ROWS`] is emptied first.
///
/// # Errors
/// A lineage value holds a quote, or a `DuckDB` failure.
pub fn stage_object(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rows: &[VWorldCadastralSilverParcelBoundaryRow],
    (record, snapshot): (&str, &str),
    (valid_from, ingested_at): (DateTime<Utc>, DateTime<Utc>),
) -> anyhow::Result<u64> {
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE pb_read (boundary_id VARCHAR, pnu VARCHAR, sido_code VARCHAR, \
         sigungu_code VARCHAR, bjdong_code VARCHAR, jibun VARCHAR, bonbun VARCHAR, bubun VARCHAR, \
         geometry_wkb BLOB, geometry_srid INTEGER, bbox_min_x DOUBLE, bbox_min_y DOUBLE, \
         bbox_max_x DOUBLE, bbox_max_y DOUBLE, geometry_checksum_sha256 VARCHAR)",
    )?;
    {
        let mut appender = connection.appender("pb_read")?;
        for row in rows {
            appender.append_row(duckdb::params![
                row.boundary_id,
                row.pnu,
                row.sido_code,
                row.sigungu_code,
                row.bjdong_code,
                row.jibun,
                row.bonbun,
                row.bubun,
                row.geometry_wkb,
                row.geometry_srid,
                row.bbox.min_x,
                row.bbox.min_y,
                row.bbox.max_x,
                row.bbox.max_y,
                row.geometry_checksum_sha256,
            ])?;
        }
        appender.flush()?;
    }
    create_contract_table(connection, contract, OBJECT_ROWS)?;
    let added = connection
        .execute(
            &format!(
                "INSERT INTO {OBJECT_ROWS} BY NAME SELECT *, '{record}' AS source_record_id, \
                 '{snapshot}' AS source_snapshot_id, to_timestamp({from}) AS valid_from_utc, \
                 NULL AS valid_to_utc, to_timestamp({at}) AS ingested_at_utc FROM pb_read",
                record = literal(record)?,
                snapshot = literal(snapshot)?,
                from = valid_from.timestamp(),
                at = ingested_at.timestamp(),
            ),
            [],
        )
        .context("DuckDB failed to stage the object's parcel rows")?;
    let added = u64::try_from(added)?;
    ensure!(
        added == u64::try_from(rows.len())?,
        "the staged object lost rows"
    );
    Ok(added)
}

/// What a pass's rows would be refused for: the Spark job's gates, by its metric names.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Refusals {
    /// Rows.
    pub rows: u64,
    /// Rows missing a required column.
    pub missing_required: u64,
    /// A PNU other than 19 digits.
    pub invalid_pnu: u64,
    /// 시도, 시군구 or 법정동 codes other than the PNU's prefixes.
    pub invalid_code_derivation: u64,
    /// An SRID other than 4326.
    pub invalid_geometry_srid: u64,
    /// A geometry that is not a little-endian WKB polygon or multipolygon.
    pub invalid_geometry_wkb: u64,
    /// A bounding box that is not finite and ordered.
    pub invalid_bbox: u64,
    /// A checksum that is not the lowercase SHA-256 of the geometry.
    pub invalid_checksum: u64,
    /// PNUs with more than one current row.
    pub duplicate_active_pnu: u64,
}

impl Refusals {
    /// Whether nothing is refused.
    #[must_use]
    pub const fn none(&self) -> bool {
        self.missing_required == 0
            && self.invalid_pnu == 0
            && self.invalid_code_derivation == 0
            && self.invalid_geometry_srid == 0
            && self.invalid_geometry_wkb == 0
            && self.invalid_bbox == 0
            && self.invalid_checksum == 0
            && self.duplicate_active_pnu == 0
    }
}

/// The refusals of `relation`, rows in the table's columns (a pass's rows).
///
/// # Errors
/// A `DuckDB` failure.
pub fn refusals(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    relation: &str,
) -> anyhow::Result<Refusals> {
    let required = contract
        .columns
        .iter()
        .filter(|column| column.required)
        .map(|column| format!("{} IS NULL", column.name))
        .collect::<Vec<_>>()
        .join(" OR ");
    let current = contract
        .current_row_predicate
        .context("silver.parcel_boundary names no current-row predicate")?;
    let finite = |column: &str| format!("(isnan({column}) OR isinf({column}))");
    let bbox = format!(
        "{} OR {} OR {} OR {} OR bbox_min_x > bbox_max_x OR bbox_min_y > bbox_max_y",
        finite("bbox_min_x"),
        finite("bbox_min_y"),
        finite("bbox_max_x"),
        finite("bbox_max_y")
    );
    let headers = POLYGONAL_WKB
        .iter()
        .map(|header| format!("'{header}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT count(*), \
           count(*) FILTER (WHERE {required}), \
           count(*) FILTER (WHERE NOT is_pnu(pnu)), \
           count(*) FILTER (WHERE sido_code IS DISTINCT FROM pnu[1:2] \
                              OR sigungu_code IS DISTINCT FROM pnu[1:5] \
                              OR bjdong_code IS DISTINCT FROM pnu[1:10]), \
           count(*) FILTER (WHERE geometry_srid IS DISTINCT FROM {GEOMETRY_SRID}), \
           count(*) FILTER (WHERE geometry_wkb IS NULL OR octet_length(geometry_wkb) <= 9 \
                              OR lower(hex(geometry_wkb))[1:10] NOT IN ({headers})), \
           count(*) FILTER (WHERE {bbox}), \
           count(*) FILTER (WHERE NOT regexp_full_match(coalesce(geometry_checksum_sha256, ''), '[0-9a-f]{{64}}') \
                              OR geometry_checksum_sha256 IS DISTINCT FROM sha256(geometry_wkb)), \
           (SELECT count(*) FROM (SELECT pnu FROM {relation} WHERE {current} GROUP BY pnu HAVING count(*) > 1)) \
         FROM {relation}"
    );
    let found: [i64; 9] = stage
        .connection()
        .query_row(&sql, [], |row| {
            Ok([
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
            ])
        })
        .context("DuckDB failed to check the parcel rows")?;
    let mut counts = [0_u64; 9];
    for (count, value) in counts.iter_mut().zip(found) {
        *count = u64::try_from(value)?;
    }
    let [rows, missing_required, invalid_pnu, invalid_code_derivation, invalid_geometry_srid, invalid_geometry_wkb, invalid_bbox, invalid_checksum, duplicate_active_pnu] =
        counts;
    Ok(Refusals {
        rows,
        missing_required,
        invalid_pnu,
        invalid_code_derivation,
        invalid_geometry_srid,
        invalid_geometry_wkb,
        invalid_bbox,
        invalid_checksum,
        duplicate_active_pnu,
    })
}

/// The 시도 (`sido_code`) edition `snapshot` has rows of in `table`.
///
/// `table` is the table at the head a load pinned (`duckdb_parquet_stage::table_at`); `None` when it
/// has no snapshot yet.
///
/// # Errors
/// A snapshot id holding a quote, or a `DuckDB` failure.
pub fn loaded_regions(
    stage: &DuckDbParquetStage,
    table: Option<&str>,
    snapshot: &str,
) -> anyhow::Result<BTreeSet<String>> {
    let Some(table) = table else {
        return Ok(BTreeSet::new());
    };
    let mut statement = stage.connection().prepare(&format!(
        "SELECT DISTINCT sido_code FROM {table} WHERE source_snapshot_id = '{}'",
        literal(snapshot)?
    ))?;
    let found = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<BTreeSet<_>, _>>()?;
    Ok(found)
}

#[cfg(test)]
mod tests;
