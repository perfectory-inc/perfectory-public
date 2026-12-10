//! The served industrial-complex boundaries in `DuckDB` inside the publisher (root ADR-0112 §7·§9,
//! ADR-0618 addendum 6), on the shared Gold versions driver as a whole-table lane (root ADR-0615).
//!
//! It was the Spark job `industrial_complex_boundary_served_gold.py`: the current official boundaries of
//! the newest edition of `silver.industrial_complex_boundary`, each joined to its complex's code in
//! `silver.industrial_complex`, with every applied `complex` edit of `silver.map_edit_ledger` (the
//! judgment is [`crate::map_edit_fold_stage`]'s, shared with the fold lane). No two complexes are
//! served under one code: the build's blocking check.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{
    industrial_complex_lakehouse_contracts, LakehouseTableContract, CURRENT_ROWS_COLUMNS,
    CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE,
};
use sha2::{Digest, Sha256};

use crate::duckdb_parquet_stage::{table_at, with_contract_columns};
use crate::kind_versions_stage::ResultCheck;
use crate::map_edit_fold_stage::{self, LEDGER_TABLE};
use crate::whole_table_stage::{WholeBuilt, WholeTableStage};

/// The unit the tiles serve the complex boundaries as, and its edits' unit.
pub const UNIT: &str = "complex";
/// The complex boundaries, one edition per provider file.
pub const SILVER: &str = "silver.industrial_complex_boundary";
/// The complexes, whose current rows give each boundary its official code.
pub const COMPLEXES: &str = "silver.industrial_complex";
/// The table this versions table replaces (root ADR-0626 rule 7: its twin).
pub const REPLACED: &str = "gold.industrial_complex_boundary_served";
/// The boundaries' one CRS (the Silver and served contracts declare it).
pub const GEOMETRY_SRID: i32 = 5186;
/// What a build reads, each at its pin.
pub const INPUTS: [&str; 3] = [SILVER, COMPLEXES, LEDGER_TABLE];
/// The tile properties besides the id; an upsert carries each.
pub const TILE_PROPERTIES: [&str; 1] = ["official_complex_code"];
/// The authority's own boundary; the others are derived and not served.
const OFFICIAL_BOUNDARY_KIND: &str = "official";
const BUILD_SQL: &str = include_str!("industrial_complex_boundary_served_stage/build.sql");
/// The Silver columns a build reads.
const SILVER_COLUMNS: &[&str] = &[
    "complex_id",
    "boundary_kind",
    "valid_to_utc",
    "geometry_wkb",
    "geometry_srid",
    "geometry_checksum_sha256",
    "source_snapshot_id",
];
/// The rules this module builds by; a commit records it.
const RULES_VERSION: &str =
    "industrial-complex-boundary-served v1: the newest edition's official boundaries with every applied complex edit";

fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// Reads the inputs at their pins: `complex_source` (each current official boundary with its code),
/// `fold_source` and `edit_ledger`.
///
/// # Errors
/// Returns an error when an input cannot be read, a Silver row is not in the layer's CRS, or a
/// boundary names a complex the complexes do not currently hold.
pub fn load(connection: &Connection, pins: &BTreeMap<String, i64>) -> anyhow::Result<()> {
    let pin = |table: &str| {
        pins.get(table)
            .copied()
            .with_context(|| format!("{table} is not pinned: the build reads it"))
    };
    let silver = contract(SILVER)?;
    let read = with_contract_columns(connection, silver, &table_at(SILVER, pin(SILVER)?)?)?;
    // The contract's one rendering of its newest edition: the newest provider file.
    let current = silver
        .newest_edition_sql(&read, SILVER_COLUMNS, "TRUE")
        .with_context(|| format!("{SILVER} appends no editions read newest first"))?;
    let complexes = contract(COMPLEXES)?;
    // The contract's current rows, its predicate applied before the newest row is chosen.
    let codes = complexes
        .current_rows_sql_template()
        .with_context(|| format!("{COMPLEXES} keeps no latest row per key"))?
        .replace(CURRENT_ROWS_COLUMNS, "complex_id, official_complex_code")
        .replace(CURRENT_ROWS_SOURCE, &table_at(COMPLEXES, pin(COMPLEXES)?)?)
        .replace(CURRENT_ROWS_FILTER, "TRUE");
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE official_boundaries AS \
             SELECT * FROM ({current}) \
             WHERE valid_to_utc IS NULL AND boundary_kind = '{OFFICIAL_BOUNDARY_KIND}';\n\
             CREATE OR REPLACE TEMP TABLE complex_source AS \
             SELECT b.complex_id, c.official_complex_code, b.geometry_wkb, b.geometry_srid, \
                    b.geometry_checksum_sha256, CAST(b.source_snapshot_id AS VARCHAR) AS source_snapshot_id \
             FROM official_boundaries b JOIN ({codes}) c USING (complex_id);\n\
             CREATE OR REPLACE TEMP VIEW fold_source AS \
             SELECT complex_id AS feature_id, geometry_checksum_sha256 FROM complex_source;"
        ))
        .context("DuckDB failed to read the complex boundaries' inputs")?;
    let (selected, joined, other_crs): (i64, i64, i64) = connection.query_row(
        &format!(
            "SELECT (SELECT count(*) FROM official_boundaries), count(*), \
                    count(*) FILTER (WHERE geometry_srid <> {GEOMETRY_SRID}) FROM complex_source"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    // A boundary that quietly vanished in the join would be a complex missing from the map with
    // nothing saying which one (the Spark job's count comparison).
    ensure!(
        selected == joined,
        "{} of {selected} current official boundaries name a complex {COMPLEXES} does not currently \
         hold, or one it holds twice",
        selected - joined
    );
    ensure!(
        other_crs == 0,
        "{other_crs} rows of {SILVER} are not EPSG:{GEOMETRY_SRID}"
    );
    // Born empty, the ledger is unpinned while it holds no snapshot (`planned_inputs`).
    map_edit_fold_stage::load_ledger(connection, UNIT, pins.get(LEDGER_TABLE).copied())
}

/// Builds `built` from what [`load`] left and returns its rows.
///
/// # Errors
/// Returns an error when `DuckDB` refuses a statement, an applied upsert lacks the complex's code,
/// or an applied edit is not in the layer's CRS.
pub fn build(connection: &Connection, silver: i64, published_at_utc: &str) -> anyhow::Result<u64> {
    ensure!(
        published_at_utc
            .bytes()
            .all(|byte| byte.is_ascii_digit() || b"-:TZ".contains(&byte)),
        "{published_at_utc:?} is not an instant"
    );
    map_edit_fold_stage::judge(connection)?;
    map_edit_fold_stage::check_applied(connection, &TILE_PROPERTIES, GEOMETRY_SRID)?;
    let through = map_edit_fold_stage::through(connection)?;
    connection
        .execute_batch(
            &BUILD_SQL
                .replace("@srid@", &GEOMETRY_SRID.to_string())
                .replace("@silver@", &silver.to_string())
                .replace("@through@", &through.to_string())
                .replace("@published@", published_at_utc),
        )
        .context("DuckDB failed to build the served complex boundaries")?;
    let rows: i64 = connection.query_row("SELECT count(*) FROM built", [], |row| row.get(0))?;
    ensure!(
        rows > 0,
        "the served set is empty; a bake of nothing would erase the layer"
    );
    Ok(u64::try_from(rows)?)
}

/// The build's code version (`foundation.build-source-sha256`).
#[must_use]
pub fn code_version() -> String {
    let mut hash = Sha256::new();
    for text in [RULES_VERSION, BUILD_SQL, map_edit_fold_stage::JUDGE_SQL] {
        hash.update(text.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

/// No complex is served twice, and no code by two complexes: an edit gave two complexes one code
/// (the Spark job refused it the same way).
#[must_use]
pub fn result_checks() -> Vec<ResultCheck> {
    vec![
        ResultCheck {
            name: "complex_id_served_twice",
            sql: "SELECT count(*) - count(DISTINCT complex_id) FROM built".to_owned(),
            blocking: true,
            samples_sql: Some(
                "SELECT complex_id FROM built GROUP BY 1 HAVING count(*) > 1 ORDER BY 1".to_owned(),
            ),
        },
        ResultCheck {
            name: "complex_code_served_twice",
            sql: "SELECT count(*) - count(DISTINCT official_complex_code) FROM built".to_owned(),
            blocking: true,
            samples_sql: Some(
                "SELECT official_complex_code FROM built GROUP BY 1 HAVING count(*) > 1 ORDER BY 1"
                    .to_owned(),
            ),
        },
    ]
}

/// The served complex boundaries as a whole-table lane.
pub struct ServedComplexBoundaries;

/// The one served complex boundary lane.
pub const SERVED_COMPLEX_BOUNDARIES: ServedComplexBoundaries = ServedComplexBoundaries;

impl WholeTableStage for ServedComplexBoundaries {
    fn inputs(&self) -> Vec<&'static str> {
        INPUTS.to_vec()
    }

    fn code_version(&self) -> String {
        code_version()
    }

    fn build(
        &self,
        connection: &Connection,
        pins: &BTreeMap<String, i64>,
        published_at_utc: &str,
    ) -> anyhow::Result<WholeBuilt> {
        load(connection, pins)?;
        let silver = pins
            .get(SILVER)
            .copied()
            .with_context(|| format!("{SILVER} is not pinned"))?;
        Ok(WholeBuilt {
            rows: build(connection, silver, published_at_utc)?,
            source_snapshot_id: silver.to_string(),
        })
    }

    fn result_checks(&self) -> Vec<ResultCheck> {
        result_checks()
    }
}

#[cfg(test)]
mod tests;
