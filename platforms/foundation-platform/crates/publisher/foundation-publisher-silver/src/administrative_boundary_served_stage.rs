//! The served administrative boundaries in `DuckDB` inside the publisher (root ADR-0112 §7·§9,
//! ADR-0618 addendum 4), on the shared Gold versions driver as a whole-table lane (root ADR-0615).
//!
//! It was the Spark job `administrative_boundary_served_gold.py`: the newest round of
//! `silver.administrative_boundary` with every applied `admin` edit of `silver.map_edit_ledger`
//! (the judgment is [`crate::map_edit_fold_stage`]'s, shared with the fold lane), and the matching
//! gate of the administrative layer (`map_matching_gate.check_admin_units`, root ADR-0113 §7) as the
//! build's blocking checks.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{industrial_complex_lakehouse_contracts, LakehouseTableContract};
use sha2::{Digest, Sha256};

use crate::duckdb_parquet_stage::{table_at, with_contract_columns};
use crate::kind_versions_stage::ResultCheck;
use crate::map_edit_fold_stage::{self, LEDGER_TABLE};
use crate::whole_table_stage::{WholeBuilt, WholeTableStage};

/// The unit the tiles serve the administrative boundaries as, and its edits' unit.
pub const UNIT: &str = "admin";
/// The 읍면동 boundaries.
pub const SILVER: &str = "silver.administrative_boundary";
/// The official code list the matching gate checks against.
pub const CODE_LIST_TABLE: &str = "silver.legal_dong_code";
/// The table this versions table replaces (root ADR-0626 rule 7: its twin).
pub const REPLACED: &str = "gold.administrative_boundary_served";
/// The boundaries' one CRS (the Silver and served contracts declare it).
pub const GEOMETRY_SRID: i32 = 4326;
/// What a build reads, each at its pin.
pub const INPUTS: [&str; 3] = [SILVER, LEDGER_TABLE, CODE_LIST_TABLE];
/// A code the official list holds in force (`map_matching_gate.EXISTS`).
const EXISTS: &str = "존재";
/// The tile properties besides the id; an upsert carries each.
pub const TILE_PROPERTIES: [&str; 3] = ["scope_kind", "canonical_code", "display_name"];
const BUILD_SQL: &str = include_str!("administrative_boundary_served_stage/build.sql");
/// The Silver columns a build reads.
const SILVER_COLUMNS: &[&str] = &[
    "administrative_unit_id",
    "scope_kind",
    "canonical_code",
    "display_name",
    "geometry_wkb",
    "geometry_srid",
    "geometry_checksum_sha256",
    "source_snapshot_id",
];
/// The rules this module builds by; a commit records it.
const RULES_VERSION: &str =
    "administrative-boundary-served v1: the newest round with every applied admin edit";

fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// Reads the inputs at their pins: `admin_source` (the newest round's rows), `fold_source`,
/// `edit_ledger` and `official_codes` (the newest code list snapshot's codes and status).
///
/// # Errors
/// Returns an error when an input cannot be read, or a Silver row is not in the layer's CRS.
pub fn load(connection: &Connection, pins: &BTreeMap<String, i64>) -> anyhow::Result<()> {
    let pin = |table: &str| {
        pins.get(table)
            .copied()
            .with_context(|| format!("{table} is not pinned: the build reads it"))
    };
    let silver = contract(SILVER)?;
    // The contract's one rendering of its newest edition: the newest round.
    let read = with_contract_columns(connection, silver, &table_at(SILVER, pin(SILVER)?)?)?;
    let current = silver
        .newest_edition_sql(&read, SILVER_COLUMNS, "TRUE")
        .with_context(|| format!("{SILVER} appends no editions read newest first"))?;
    let codes = table_at(CODE_LIST_TABLE, pin(CODE_LIST_TABLE)?)?;
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE admin_source AS \
             SELECT administrative_unit_id, scope_kind, canonical_code, display_name, geometry_wkb, \
                    geometry_srid, geometry_checksum_sha256, \
                    CAST(source_snapshot_id AS VARCHAR) AS source_snapshot_id FROM ({current});\n\
             CREATE OR REPLACE TEMP VIEW fold_source AS \
             SELECT administrative_unit_id AS feature_id, geometry_checksum_sha256 FROM admin_source;\n\
             CREATE OR REPLACE TEMP TABLE official_codes AS \
             SELECT DISTINCT region_cd AS code, status FROM {codes} \
             WHERE snapshot_date = (SELECT max(snapshot_date) FROM {codes});"
        ))
        .context("DuckDB failed to read the administrative boundaries' inputs")?;
    let other_crs: i64 = connection.query_row(
        &format!("SELECT count(*) FROM admin_source WHERE geometry_srid <> {GEOMETRY_SRID}"),
        [],
        |row| row.get(0),
    )?;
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
/// Returns an error when `DuckDB` refuses a statement, an applied upsert lacks a tile property, or an
/// applied edit is not in the layer's CRS.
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
        .context("DuckDB failed to build the served administrative boundaries")?;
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

fn check(name: &'static str, sql: &str, samples_sql: &str) -> ResultCheck {
    ResultCheck {
        name,
        sql: sql.to_owned(),
        blocking: true,
        samples_sql: Some(samples_sql.to_owned()),
    }
}

/// The matching gate of the administrative layer (root ADR-0113 §7, `check_admin_units`).
///
/// Every code is one the official list holds in force, no id and no code is served twice, every 시도
/// in force has a unit, and no id the head serves is gone but one an applied edit deleted.
#[must_use]
pub fn matching_checks() -> Vec<ResultCheck> {
    let unofficial = format!(
        "FROM built b LEFT JOIN official_codes o ON o.code = b.canonical_code \
         WHERE o.status IS DISTINCT FROM '{EXISTS}'"
    );
    let sidos = format!(
        "FROM official_codes o WHERE o.status = '{EXISTS}' AND o.code LIKE '__00000000' \
         AND substr(o.code, 1, 2) NOT IN (SELECT substr(canonical_code, 1, 2) FROM built)"
    );
    let deleted = "SELECT l.feature_id FROM edit_ledger l JOIN edit_outcomes o USING (change_seq) \
         WHERE o.reason IS NULL AND l.op = 'delete'";
    let vanished = format!(
        "FROM current_rows c WHERE c.administrative_unit_id NOT IN (SELECT administrative_unit_id FROM built) \
         AND c.administrative_unit_id NOT IN ({deleted})"
    );
    vec![
        check(
            "admin_code_not_in_official_list",
            &format!("SELECT count(*) {unofficial}"),
            &format!("SELECT b.canonical_code {unofficial} ORDER BY 1"),
        ),
        check(
            "admin_id_served_twice",
            "SELECT count(*) - count(DISTINCT administrative_unit_id) FROM built",
            "SELECT administrative_unit_id FROM built GROUP BY 1 HAVING count(*) > 1 ORDER BY 1",
        ),
        check(
            "admin_code_served_twice",
            "SELECT count(*) - count(DISTINCT canonical_code) FROM built",
            "SELECT canonical_code FROM built GROUP BY 1 HAVING count(*) > 1 ORDER BY 1",
        ),
        check(
            "admin_sido_with_no_unit",
            &format!("SELECT count(*) {sidos}"),
            &format!("SELECT o.code {sidos} ORDER BY 1"),
        ),
        check(
            "admin_id_served_before_is_gone",
            &format!("SELECT count(*) {vanished}"),
            &format!("SELECT c.administrative_unit_id {vanished} ORDER BY 1"),
        ),
    ]
}

/// The served administrative boundaries as a whole-table lane.
pub struct ServedAdministrativeBoundaries;

/// The one served administrative boundary lane.
pub const SERVED_ADMINISTRATIVE_BOUNDARIES: ServedAdministrativeBoundaries =
    ServedAdministrativeBoundaries;

impl WholeTableStage for ServedAdministrativeBoundaries {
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
        matching_checks()
    }
}

#[cfg(test)]
mod tests;
