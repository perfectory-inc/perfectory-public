//! The relation lines of the land movement history in `DuckDB`.
//!
//! `silver.land_transfer_relation` holds one row per current event of `silver.land_transfer_history`
//! whose reason sentence names the other parcel of an official link: 등록전환 (10, 11) and 지번변경
//! (43), read from their fixed forms (`relations.sql`). A build reads the history at one pin, once,
//! and compares its lines with the table's current rows (`silver_changes`): it appends the lines
//! that are new or changed and a removal marker per line the history no longer holds. Its id is the
//! history snapshot and the rules' version, so the same history read by the same rules is a build
//! the table records already, and a new history or new rules is a build. The lineage lane runs it
//! (`run-lineage-stewardship`, `STEPS=lineage`), before the derive that reads it.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context};
use lakehouse_domain::{SILVER_LAND_TRANSFER_HISTORY, SILVER_LAND_TRANSFER_RELATION};

use crate::{
    duckdb_parquet_stage::{with_contract_columns, DuckDbParquetStage},
    silver_changes,
};

const RELATIONS_SQL: &str = include_str!("land_transfer_relation_stage/relations.sql");
/// The functions it reads a lot by.
const LOT_SQL: &str = concat!(
    include_str!("../../../../datasets/functions/lot_of.sql"),
    include_str!("../../../../datasets/functions/lot_pnu.sql"),
);
/// The history's columns the lines are read from.
const HISTORY_COLUMNS: [&str; 5] = [
    "pnu",
    "transfer_history_seq",
    "reason_code",
    "reason",
    "moved_at",
];

/// The table the lines are built into.
pub const RELATION_TABLE: lakehouse_domain::TableName = SILVER_LAND_TRANSFER_RELATION.table_name;
/// The table they are read from.
pub const HISTORY_TABLE: lakehouse_domain::TableName = SILVER_LAND_TRANSFER_HISTORY.table_name;
/// The temp table a build leaves: the rows to append.
pub const APPENDED: &str = "land_transfer_relation_appended";

/// The id of the build of the history at `history_snapshot` under the lane's code version
/// `code`: what the table records, so a new version builds again.
#[must_use]
pub fn build_id(history_snapshot: i64, code: &str) -> String {
    let code: String = code.chars().take(16).collect();
    format!("land-transfer-relation-{history_snapshot}-{code}")
}

/// Whether `recorded`, the builds the table records, holds one of the history at `history_snapshot`,
/// under whatever code.
#[must_use]
pub fn reads_history(recorded: &BTreeSet<String>, history_snapshot: i64) -> bool {
    let build = build_id(history_snapshot, "");
    recorded.iter().any(|id| id.starts_with(&build))
}

/// What one build found.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct RelationBuild {
    /// The build's id ([`build_id`]).
    pub build_id: String,
    /// The lines of the history's current rows.
    pub lines: u64,
    /// The rows to append: the lines new or changed and the removal markers.
    pub appended: u64,
    /// Of them, the removal markers.
    pub removed: u64,
    /// Per reason code, the lines read (`parsed`) and not read (`unparsed`).
    pub parse: BTreeMap<String, BTreeMap<String, u64>>,
}

/// Builds the lines of the history read at `history` into [`APPENDED`].
///
/// `history` is its pinned relation (`duckdb_parquet_stage::table_at`); `current` is the table's
/// rows the build compares with (`silver_load_pass::PassRows::current`); `code` is the lane's code
/// version ([`build_id`]).
///
/// # Errors
/// A build id holding a quote, or a `DuckDB` failure.
// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
pub fn stage_relations(
    stage: &DuckDbParquetStage,
    history: &str,
    current: &str,
    history_snapshot: i64,
    code: &str,
    ingested_at_epoch_seconds: i64,
) -> anyhow::Result<RelationBuild> {
    let build_id = build_id(history_snapshot, code);
    let snapshot = history_snapshot.to_string();
    ensure!(!build_id.contains('\''), "a build id holds a quote");
    let connection = stage.connection();
    connection.execute_batch(LOT_SQL)?;
    let history_removal = silver_changes::removal_column(&SILVER_LAND_TRANSFER_HISTORY)
        .context("the land movement history keeps removal markers")?;
    let removal = silver_changes::removal_column(&SILVER_LAND_TRANSFER_RELATION)
        .context("the relation lines keep removal markers")?;
    let history_current = SILVER_LAND_TRANSFER_HISTORY
        .current_rows_sql_template()
        .context("the land movement history keeps versions per key")?
        .replace("{columns}", &HISTORY_COLUMNS.join(", "))
        .replace("{source}", "relation_history_keys")
        .replace("{filter}", "TRUE");
    connection
        .execute_batch(
            &RELATIONS_SQL
                .replace("{history_current}", &history_current)
                .replace("{history_removal}", history_removal)
                .replace("{removal}", removal)
                .replace(
                    "{history}",
                    &with_contract_columns(connection, &SILVER_LAND_TRANSFER_HISTORY, history)?,
                )
                .replace("{build}", &build_id)
                .replace("{snapshot}", &snapshot)
                .replace("{ingested}", &ingested_at_epoch_seconds.to_string()),
        )
        .context("DuckDB failed to read the relation lines of the land movement history")?;
    let (appended, removed) = silver_changes::removal_changes_of(
        stage,
        &SILVER_LAND_TRANSFER_RELATION,
        Some(current),
        ("relation_lines", APPENDED),
        true,
        (&build_id, &snapshot, ingested_at_epoch_seconds),
    )?;
    let mut parse: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    let mut lines = 0;
    let mut statement = connection.prepare(
        "SELECT reason_code, parse_status, count(*) FROM relation_lines GROUP BY ALL ORDER BY ALL",
    )?;
    let counted = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for counted in counted {
        let (code, status, count) = counted?;
        let count = u64::try_from(count)?;
        lines += count;
        parse.entry(code).or_default().insert(status, count);
    }
    Ok(RelationBuild {
        build_id,
        lines,
        appended,
        removed,
        parse,
    })
}

#[cfg(test)]
mod tests;
