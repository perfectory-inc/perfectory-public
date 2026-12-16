//! One industrial-complex boundary file's rows of `silver.industrial_complex_boundary`.
//!
//! Built in `DuckDB` inside the publisher (root ADR-0240), for the AWS lane `complex_boundary_release`
//! (root ADR-0618 addendum 6). It was the Spark job `industrial_complex_boundaries_handoff_to_silver.py`: the export's
//! rows (`complex_id` and `sido_code` left null) joined by `official_complex_code` to the current rows
//! of `silver.industrial_complex`, which give both. The join's drops are counted, not hidden: a boundary
//! whose code names no complex (`orphans`), and one whose complex states no 시도 (`without_sido`): the
//! 시도 is a required column. A file that draws one complex twice is refused.

use std::path::Path;

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{
    industrial_complex_lakehouse_contracts, LakehouseTableContract, CURRENT_ROWS_COLUMNS,
    CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE,
};

use crate::duckdb_parquet_stage::{create_contract_table, sql_path};

/// The table this stage's rows go to.
pub const TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_INDUSTRIAL_COMPLEX_BOUNDARIES.table_name;
/// The complexes whose current rows give each boundary its id and 시도.
pub const COMPLEXES: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_INDUSTRIAL_COMPLEXES.table_name;
/// The Bronze source of the boundary files.
pub const SOURCE_SLUG: &str = "vworldkr__industrial_complex_boundary";
/// The stage table holding one file's rows in the table's columns.
pub const EDITION_ROWS: &str = "icb_edition_rows";

/// What one file's rows became.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Staged {
    /// The rows staged in [`EDITION_ROWS`].
    pub rows: u64,
    /// Boundaries whose code names no current complex.
    pub orphans: u64,
    /// Boundaries whose complex states no 시도.
    pub without_sido: u64,
}

/// The lakehouse contract of `table`.
///
/// # Errors
/// No contract names it.
pub fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// Stages the export's JSONL `handoff` (one file's rows) joined to the current rows of `complexes`
/// (a relation `DuckDB` reads, the complexes' table at its pin) in [`EDITION_ROWS`].
///
/// # Errors
/// The handoff already carries an id or a 시도, the file draws one complex twice, the complexes
/// hold one code twice, or a `DuckDB` failure.
pub fn stage_edition(
    connection: &Connection,
    handoff: &Path,
    complexes: &str,
) -> anyhow::Result<Staged> {
    let path = sql_path(handoff)?;
    let current = contract(COMPLEXES.as_str())?
        .current_rows_sql_template()
        .with_context(|| format!("{COMPLEXES} keeps no latest row per key"))?
        .replace(
            CURRENT_ROWS_COLUMNS,
            "complex_id, official_complex_code, sido_code",
        )
        .replace(CURRENT_ROWS_SOURCE, complexes)
        .replace(CURRENT_ROWS_FILTER, "TRUE");
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE icb_handoff AS SELECT * FROM read_json('{path}', \
               format = 'newline_delimited', columns = {{boundary_id: 'VARCHAR', complex_id: 'VARCHAR', \
               sido_code: 'VARCHAR', boundary_kind: 'VARCHAR', geometry_srid: 'INTEGER', \
               bbox_min_x: 'DOUBLE', bbox_min_y: 'DOUBLE', bbox_max_x: 'DOUBLE', bbox_max_y: 'DOUBLE', \
               centroid_x: 'DOUBLE', centroid_y: 'DOUBLE', area_sqm_calculated: 'DOUBLE', \
               geometry_checksum_sha256: 'VARCHAR', source_record_id: 'VARCHAR', \
               source_snapshot_id: 'VARCHAR', valid_from_utc: 'VARCHAR', valid_to_utc: 'VARCHAR', \
               ingested_at_utc: 'VARCHAR', official_complex_code: 'VARCHAR', geometry_wkb_hex: 'VARCHAR', \
               geometry_wkb_encoding: 'VARCHAR'}});\n\
             CREATE OR REPLACE TEMP TABLE icb_complexes AS {current};"
        ))
        .context("DuckDB failed to read the boundary handoff and the complexes")?;
    let (filled, drawn_twice, codes_twice, encodings): (i64, i64, i64, i64) = connection.query_row(
        "SELECT (SELECT count(*) FROM icb_handoff WHERE complex_id IS NOT NULL OR sido_code IS NOT NULL), \
                (SELECT count(*) FROM (SELECT official_complex_code FROM icb_handoff \
                                       WHERE valid_to_utc IS NULL GROUP BY 1 HAVING count(*) > 1)), \
                (SELECT count(*) FROM (SELECT official_complex_code FROM icb_complexes \
                                       GROUP BY 1 HAVING count(*) > 1)), \
                (SELECT count(*) FROM icb_handoff WHERE lower(trim(geometry_wkb_encoding)) <> 'hex')",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    // The id has one derivation, the one the complexes' load writes: a second one agrees only until
    // either changes (the Spark job's refusal).
    ensure!(
        filled == 0,
        "{filled} handoff rows already carry complex_id or sido_code; they come off {COMPLEXES}"
    );
    ensure!(
        drawn_twice == 0,
        "{drawn_twice} complexes are drawn twice in one file"
    );
    ensure!(
        codes_twice == 0,
        "{codes_twice} codes name two current complexes in {COMPLEXES}"
    );
    ensure!(encodings == 0, "{encodings} handoff geometries are not hex");
    let (orphans, without_sido): (i64, i64) = connection.query_row(
        "SELECT count(*) FILTER (WHERE c.official_complex_code IS NULL), \
                count(*) FILTER (WHERE c.official_complex_code IS NOT NULL \
                                 AND coalesce(length(c.sido_code), 0) = 0) \
         FROM icb_handoff h LEFT JOIN icb_complexes c USING (official_complex_code)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    create_contract_table(connection, contract(TABLE.as_str())?, EDITION_ROWS)?;
    let rows = connection
        .execute(
            &format!(
                "INSERT INTO {EDITION_ROWS} BY NAME \
                 SELECT trim(h.boundary_id) AS boundary_id, c.complex_id, c.sido_code, \
                        trim(h.boundary_kind) AS boundary_kind, \
                        unhex(lower(trim(h.geometry_wkb_hex))) AS geometry_wkb, h.geometry_srid, \
                        h.bbox_min_x, h.bbox_min_y, h.bbox_max_x, h.bbox_max_y, h.centroid_x, h.centroid_y, \
                        h.area_sqm_calculated, lower(trim(h.geometry_checksum_sha256)) AS geometry_checksum_sha256, \
                        trim(h.source_record_id) AS source_record_id, \
                        trim(h.source_snapshot_id) AS source_snapshot_id, \
                        CAST(h.valid_from_utc AS TIMESTAMPTZ) AS valid_from_utc, \
                        CAST(h.valid_to_utc AS TIMESTAMPTZ) AS valid_to_utc, \
                        CAST(h.ingested_at_utc AS TIMESTAMPTZ) AS ingested_at_utc \
                 FROM icb_handoff h JOIN icb_complexes c USING (official_complex_code) \
                 WHERE length(c.sido_code) > 0"
            ),
            [],
        )
        .context("DuckDB failed to stage the boundary rows")?;
    let checksums: i64 = connection.query_row(
        &format!(
            "SELECT count(*) FROM {EDITION_ROWS} \
             WHERE geometry_wkb IS NULL OR NOT regexp_full_match(geometry_checksum_sha256, '[0-9a-f]{{64}}') \
                OR sha256(geometry_wkb) <> geometry_checksum_sha256"
        ),
        [],
        |row| row.get(0),
    )?;
    ensure!(
        checksums == 0,
        "{checksums} staged geometries do not match their checksum"
    );
    Ok(Staged {
        rows: u64::try_from(rows)?,
        orphans: u64::try_from(orphans)?,
        without_sido: u64::try_from(without_sido)?,
    })
}

#[cfg(test)]
mod tests;
