//! What every polygon unit's served edition shares (root ADR-0112 §7·§9, ADR-0621), in `DuckDB`.
//!
//! It was `served_gold_common.py`'s fold. A unit's stage reads its ledgered edits ([`load_ledger`])
//! and leaves `fold_source` (what its current Silver serves: `feature_id`, `geometry_checksum_sha256`);
//! [`judge`] then leaves `edit_outcomes` (each edit and why it is stale, `reason` null for an applied
//! one) and `edit_last_applied` (each edited feature's newest applied edit). The served edition is
//! built from those, and the map-edit fold lane records the same outcomes in `gold.map_edit_stale`.

use anyhow::{ensure, Context};
use duckdb::Connection;

use crate::duckdb_parquet_stage::table_at;

/// The version of the rows this module shapes (root ADR-0653).
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "1";

/// The append-only ledger of staff polygon edits.
pub const LEDGER_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_MAP_EDIT_LEDGER.table_name;
/// The edits a build left out, appended when an edit's outcome changes (root ADR-0621 §5).
pub const STALE_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::lakehouse::GOLD_MAP_EDIT_STALE.table_name;
/// The judgment ([`judge`]).
pub const JUDGE_SQL: &str = include_str!("map_edit_fold_stage/judge.sql");
/// Why a standing edit is not applied (root ADR-0621 §4); an applied edit has no reason.
pub const STALE_REASONS: [&str; 5] = [
    "pin_unreadable",
    "source_changed",
    "source_removed_id",
    "source_gained_id",
    "absent_at_base",
];

fn plain(text: &str) -> anyhow::Result<&str> {
    ensure!(
        !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'),
        "{text:?} is not a plain unit name"
    );
    Ok(text)
}

/// Reads `unit`'s ledgered edits at `pin` into `edit_ledger`, empty with no pin.
///
/// Born empty (`lakehouse_domain::lakehouse::BORN_EMPTY_TABLES`), the ledger holds no edit while it
/// holds no snapshot, and a build leaves it unpinned then.
///
/// # Errors
/// Returns an error when the ledger cannot be read or holds one change twice.
pub fn load_ledger(connection: &Connection, unit: &str, pin: Option<i64>) -> anyhow::Result<()> {
    let Some(pin) = pin else {
        return connection
            .execute_batch(
                "CREATE OR REPLACE TEMP TABLE edit_ledger (change_seq BIGINT, feature_id VARCHAR, \
                 op VARCHAR, geometry_wkb BLOB, geometry_srid INTEGER, \
                 geometry_checksum_sha256 VARCHAR, properties_json VARCHAR, \
                 base_source_snapshot_id VARCHAR, base_geometry_checksum_sha256 VARCHAR);",
            )
            .with_context(|| format!("DuckDB failed to stage an empty {LEDGER_TABLE} for {unit}"));
    };
    let ledger = table_at(
        LEDGER_TABLE.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(pin),
    )?;
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE edit_ledger AS \
             SELECT CAST(change_seq AS BIGINT) AS change_seq, feature_id, op, geometry_wkb, \
                    geometry_srid, geometry_checksum_sha256, properties_json, \
                    base_source_snapshot_id, base_geometry_checksum_sha256 \
             FROM {ledger} WHERE unit = '{}';",
            plain(unit)?
        ))
        .with_context(|| format!("DuckDB failed to read {LEDGER_TABLE} for {unit}"))?;
    let (rows, changes): (i64, i64) = connection.query_row(
        "SELECT count(*), count(DISTINCT change_seq) FROM edit_ledger",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        rows == changes,
        "{LEDGER_TABLE} holds {rows} {unit} rows over {changes} changes: a change is ledgered twice"
    );
    Ok(())
}

/// Judges every edit of `edit_ledger` against `fold_source` ([`JUDGE_SQL`]).
///
/// # Errors
/// Returns an error when `DuckDB` refuses the judgment, or `fold_source` serves one feature twice.
pub fn judge(connection: &Connection) -> anyhow::Result<()> {
    let (rows, features): (i64, i64) = connection.query_row(
        "SELECT count(*), count(DISTINCT feature_id) FROM fold_source",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        rows == features,
        "the current Silver serves {rows} rows over {features} features: an edit's target is ambiguous"
    );
    connection
        .execute_batch(JUDGE_SQL)
        .context("DuckDB failed to judge the ledgered edits")
}

/// Refuses an applied upsert that lacks one of `properties` (a tile property) or is not in
/// `srid`, the layer's CRS: [`judge`] left `edit_last_applied`.
///
/// # Errors
/// Returns an error when such an upsert is applied, or `DuckDB` cannot count them.
pub fn check_applied(
    connection: &Connection,
    properties: &[&str],
    srid: i32,
) -> anyhow::Result<()> {
    let lacking = properties
        .iter()
        .map(|name| {
            plain(name).map(|name| {
                format!("coalesce(json_extract_string(properties_json, '$.{name}'), '') = ''")
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?
        .join(" OR ");
    let (unprovided, other_crs): (i64, i64) = connection.query_row(
        &format!(
            "SELECT count(*) FILTER (WHERE {lacking}), \
                    count(*) FILTER (WHERE geometry_srid <> {srid}) \
             FROM edit_last_applied WHERE op = 'upsert'"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        unprovided == 0 && other_crs == 0,
        "{unprovided} applied upserts lack a tile property of {properties:?} and {other_crs} are not EPSG:{srid}"
    );
    Ok(())
}

/// The newest change the ledger holds, 0 when it holds none: what a build folds through.
///
/// # Errors
/// Returns an error when `edit_ledger` cannot be read.
pub fn through(connection: &Connection) -> anyhow::Result<i64> {
    Ok(connection.query_row(
        "SELECT coalesce(max(change_seq), 0) FROM edit_ledger",
        [],
        |row| row.get(0),
    )?)
}

#[cfg(test)]
mod tests;
