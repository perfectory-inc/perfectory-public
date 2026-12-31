//! Bronze objects of JSON lines (`format: json_lines`): an entry's one SQL reads the
//! object's lines and makes a relation per table it loads, and each relation is compared with its
//! table as the table's contract says.
//!
//! The collector lands gzip JSON Lines objects; `plan-silver-load-objects` fetches the ones the entry's
//! table (its read record) does not record yet. For each object the entry's `sql` (its lines, joined)
//! reads [`LINES`] with the shared value readers (`python_values.sql`) and makes every relation of
//! `relations`; [`changed`] then keeps, per relation, the rows its table appends. The caller adds
//! them to each table's pass, commits the other tables, then the read record, once per pass
//! (`silver_load_pass`).

use std::collections::BTreeMap;

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use foundation_publisher_core::lakehouse_data_commit::Cells;
use lakehouse_domain::LakehouseTableContract;

use super::{count, text, texts, FileEntry, PlannedFile};
use crate::{
    duckdb_parquet_stage::DuckDbParquetStage, row_account_count::read_cells, silver_changes,
};

/// The relation an object's lines are read into: `(line_number BIGINT, line VARCHAR)`, its non-blank
/// lines numbered from 1.
pub const LINES: &str = "object_lines";

/// Whether `name` is a plain SQL identifier.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

impl FileEntry {
    /// Whether the entry is a Bronze object of JSON lines.
    ///
    /// # Errors
    /// The entry names no format.
    pub fn json_lines(&self) -> anyhow::Result<bool> {
        Ok(self.format()? == "json_lines")
    }

    /// The relations the entry's SQL makes and the table each one loads, in the entry's order. The
    /// entry's own table, the read record its plan is decided from, is one of them.
    ///
    /// # Errors
    /// `relations` is not a map of plain relation names to tables a contract declares, or leaves out
    /// the entry's table.
    pub fn relations(&self) -> anyhow::Result<Vec<(String, String)>> {
        let relations = self.entry["relations"]
            .as_object()
            .with_context(|| format!("{}: relations is not a map", self.slug))?
            .iter()
            .filter(|(relation, _)| !relation.starts_with('$'))
            .map(|(relation, table)| {
                ensure!(
                    plain(relation),
                    "{}: {relation:?} is not a plain relation name",
                    self.slug
                );
                let table = text(table, "relations")?;
                ensure!(
                    lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(table)
                        .is_some(),
                    "{}: no contract declares the table {table}",
                    self.slug
                );
                Ok((relation.clone(), table.to_owned()))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        ensure!(
            relations.iter().any(|(_, table)| *table == self.table),
            "{}: no relation loads the entry's table {}",
            self.slug,
            self.table
        );
        Ok(relations)
    }

    /// The entry's SQL with its `sql_parameters` (field names and JSON pointers of its source
    /// contract) in place.
    fn lines_sql(&self) -> anyhow::Result<String> {
        let mut sql = texts(&self.entry["sql"], "sql")?.join("\n");
        if let Some(parameters) = self.entry.get("sql_parameters") {
            for (name, value) in parameters
                .as_object()
                .with_context(|| format!("{}: sql_parameters is not a map", self.slug))?
            {
                let value = text(value, "sql_parameters")?;
                ensure!(
                    plain(&value.replace('/', "")),
                    "{}: the parameter {name} {value:?} is not a plain field name or pointer",
                    self.slug
                );
                sql = sql.replace(&format!("{{{name}}}"), value);
            }
        }
        Ok(sql)
    }
}

/// `text`, refused when it holds a quote: it goes into the SQL as a literal's body.
fn unquoted(text: &str) -> anyhow::Result<&str> {
    ensure!(
        !text.contains('\'') && !text.contains('\\'),
        "{text:?} must not hold a quote"
    );
    Ok(text)
}

/// Reads the object `planned` into [`LINES`] and runs the entry's SQL over it.
///
/// The SQL makes every relation of [`FileEntry::relations`]; the object's `source_snapshot_id`, its ledger row's
/// `collected_at`.
///
/// # Errors
/// The plan carries no `collected_at`, the object is neither gzip nor UTF-8 text, or `DuckDB` refuses
/// a line (the SQL refuses what the collector does not write).
// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
pub fn stage_lines(
    stage: &DuckDbParquetStage,
    file: &FileEntry,
    planned: &PlannedFile,
    ingested_at: DateTime<Utc>,
) -> anyhow::Result<String> {
    let snapshot = crate::silver_load_plan::snapshot_id(&planned.ledger)?;
    stage.load_lines(&planned.path, LINES)?;
    let sql = file
        .lines_sql()?
        .replace("{object_key}", unquoted(&planned.object_key)?)
        .replace("{snapshot_id}", unquoted(&snapshot)?)
        .replace(
            "{ingested_at_epoch_seconds}",
            &ingested_at.timestamp().to_string(),
        );
    stage
        .connection()
        .execute_batch(&sql)
        .with_context(|| format!("DuckDB failed to read {}", planned.object_key))?;
    Ok(snapshot)
}

/// The relation [`changed`] leaves `relation`'s appended rows in.
#[must_use]
pub fn changed_relation(relation: &str) -> String {
    format!("{relation}_changed")
}

/// What one relation of an object holds and appends.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelationRows {
    /// Rows the object made.
    pub rows: u64,
    /// Of those, the rows its table appends.
    pub appended: u64,
    /// Of each column of its rows read from a text, the cells written and those that gave no value.
    pub cells: BTreeMap<String, Cells>,
}

/// [`changed_relation`]: the rows of `relation` whose key is new or whose content differs.
///
/// Content is every column but the load's; it differs from the key's current row in `compared_with`, the pass's rows of the table
/// (the head and what the objects before added, `silver_load_pass::PassRows::current`). An object
/// holds only what it read, so a key it lacks is not removed.
///
/// # Errors
/// The table keeps no versions per key, its key is not among its compared columns, `relation` is
/// no plain name, or `DuckDB` fails.
pub fn changed(
    stage: &DuckDbParquetStage,
    relation: &str,
    contract: &LakehouseTableContract,
    compared_with: &str,
) -> anyhow::Result<RelationRows> {
    ensure!(plain(relation), "{relation:?} is not a plain relation name");
    let Some(latest) = contract.current_row_latest() else {
        bail!(
            "{}: a table of JSON lines keeps versions per key",
            contract.table_name
        );
    };
    let compared = contract
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| !silver_changes::is_load_column(contract, name))
        .collect::<Vec<_>>();
    ensure!(
        latest.key.iter().all(|column| compared.contains(column)),
        "{}'s key must be among its compared columns",
        contract.table_name
    );
    let cells = read_cells(stage.connection(), relation)?;
    let key = latest.key.join(", ");
    let same_row = compared
        .iter()
        .map(|column| format!("c.{column} IS NOT DISTINCT FROM r.{column}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let current = latest.current_rows_sql(
        compared_with,
        &compared,
        &format!("({key}) IN (SELECT {key} FROM {relation})"),
    );
    stage
        .connection()
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {changed} AS SELECT r.* FROM {relation} r \
             WHERE NOT EXISTS (SELECT 1 FROM ({current}) c WHERE {same_row})",
            changed = changed_relation(relation),
        ))
        .with_context(|| format!("DuckDB failed to compare {relation} with its table"))?;
    Ok(RelationRows {
        rows: count(stage, relation)?,
        appended: count(stage, &changed_relation(relation))?,
        cells,
    })
}

#[cfg(test)]
mod tests;
