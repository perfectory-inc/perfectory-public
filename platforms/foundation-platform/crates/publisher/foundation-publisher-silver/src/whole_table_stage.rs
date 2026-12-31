//! What a whole-table lane gives the shared versions build.
//!
//! A Gold that no PNU keys (the industrial-complex catalog, keyed by its complex) is one partition:
//! the shared build plans it as it plans every lane (the inputs' pins, the base commit), lets the
//! stage read its inputs and build the whole table in one pass, diffs it by the versions table's
//! current-row key and appends the keys that changed in one commit. The stage knows nothing of the
//! plan, the diff or the commit; the build knows nothing of the stage's SQL.

use std::collections::BTreeMap;

use duckdb::Connection;

use crate::kind_versions_stage::ResultCheck;

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "1";

/// What one whole build left.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WholeBuilt {
    /// The rows of `built`.
    pub rows: u64,
    /// What every row records as the snapshot it was built from (`source_snapshot_id`).
    pub source_snapshot_id: String,
}

/// The reference a whole-table stage reads `table`'s current rows through.
///
/// Its current table at the snapshot `pins` holds under the current table's name, or `table` at its
/// pin when it keeps no versions per key. A versioned table's history is never read in its place.
///
/// # Errors
/// Returns an error when `table` or its current table is not pinned.
pub fn current_input(table: &str, pins: &BTreeMap<String, i64>) -> anyhow::Result<String> {
    crate::input_source::Source::Pinned {
        catalog: crate::duckdb_parquet_stage::LAKEHOUSE_CATALOG,
        pins: &crate::input_source::InputPins(pins.clone()),
    }
    .current(table)
}

/// A whole-table lane's stage.
pub trait WholeTableStage {
    /// Every input, each read at its pin.
    fn inputs(&self) -> Vec<&'static str>;
    /// Reads every input at `pins` and leaves `built`: the whole table in the versions table's content
    /// columns, every row stamped `published_at_utc`. `pins` also holds, under its own name, the
    /// snapshot of each versioned input's current table, which the stage reads that input through
    /// ([`current_input`]).
    ///
    /// # Errors
    /// Returns an error when an input is not pinned or cannot be read, or a row breaks the stage's
    /// own gate.
    fn build(
        &self,
        connection: &Connection,
        pins: &BTreeMap<String, i64>,
        published_at_utc: &str,
    ) -> anyhow::Result<WholeBuilt>;
    /// The lane's own checks of the result, run before the commit: the same shape
    /// as a 시도 lane's, over the whole of `built`, `appended` and `current_rows`.
    fn result_checks(&self) -> Vec<ResultCheck> {
        Vec::new()
    }
}

/// The key and the content of each row of `built`, built for the table of `contract`: what a commit compares, and none of
/// the stamps.
#[cfg(test)]
pub(crate) fn content_for_test(
    connection: &Connection,
    contract: &lakehouse_domain::LakehouseTableContract,
) -> anyhow::Result<Vec<String>> {
    let columns = [
        crate::silver_changes::table_key(contract)?,
        contract.content_columns(),
    ]
    .concat();
    Ok(connection
        .prepare(&format!(
            "SELECT to_json(b)::VARCHAR FROM (SELECT {} FROM built) b ORDER BY ALL",
            columns.join(", ")
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}
