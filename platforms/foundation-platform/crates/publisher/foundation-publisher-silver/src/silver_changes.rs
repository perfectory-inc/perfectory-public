//! The changed rows a Silver load that left Spark appends.
//!
//! Of a newest-per-key table: the staged rows whose key is new or whose content differs from the
//! table's current rows at the head it pinned. The Spark loads called it `changed_only`; the
//! `DuckDB` stages share it here.

use anyhow::{ensure, Context};
use lakehouse_domain::{lakehouse::REMOVED_MARKER, LakehouseRowVersions, LakehouseTableContract};

use crate::duckdb_parquet_stage::{with_contract_columns, DuckDbParquetStage};

/// Columns a load writes, not the source: never compared. The table's removal column is one too
/// ([`is_load_column`]).
pub const LOAD_COLUMNS: [&str; 4] = [
    "source_record_id",
    "source_line_number",
    "source_snapshot_id",
    "ingested_at_utc",
];

/// The table's removal column, as its contract's `current_row_latest.removal_column` names it:
/// `None` for a table that keeps no removal markers.
///
/// Lane SQL names the column only through this: 2026-11-27 22:06Z the court auction Silver load
/// failed on its 법정동 follow, which named the item table's removal column over
/// `silver.court_auction_sale_result`, whose contract keeps no markers and whose table has no such
/// column (`tools/semgrep/rules/removal-column-from-contract.yml`).
#[must_use]
pub fn removal_column(contract: &LakehouseTableContract) -> Option<&'static str> {
    contract
        .current_row_latest()
        .and_then(|latest| latest.removal_column)
}

/// Whether the load writes `column` of the table: one of [`LOAD_COLUMNS`] or its removal column.
#[must_use]
pub fn is_load_column(contract: &LakehouseTableContract, column: &str) -> bool {
    LOAD_COLUMNS.contains(&column) || removal_column(contract) == Some(column)
}

/// A predicate over the table's columns that holds on a removal marker; `FALSE` for a table that
/// keeps none.
#[must_use]
pub fn removed(contract: &LakehouseTableContract) -> String {
    removal_column(contract).map_or_else(
        || "FALSE".to_owned(),
        |column| format!("{column} = '{REMOVED}'"),
    )
}

/// Columns of a row that follow from its others and cost too much to work out for every row a run
/// reads.
///
/// `built` holds them as null and the diff fills them in on the rows it appends: a new or changed
/// row, and one whose `rule` is not the build's. An unchanged row keeps what the head holds. They
/// are no part of the row's digest.
#[derive(Clone, Copy, Debug)]
pub struct AppendedColumns {
    /// The column of the rule they were worked out by, which `built` holds on every row.
    pub rule: &'static str,
    /// Each column, and its SQL over the row `b` of `built`.
    pub values: &'static [(&'static str, &'static str)],
}

const CHANGED_SQL: &str = include_str!("silver_changes/changed.sql");
const EDITIONS_SQL: &str = include_str!("silver_changes/editions.sql");
const REMOVALS_SQL: &str = include_str!("silver_changes/removals.sql");

/// The table at `head` as a load names it.
///
/// The one snapshot read of every compare here: a load's pinned head, read right before the append
/// pinned on it, so the pin is the head (`SnapshotPin::head`).
///
/// # Errors
/// As [`crate::duckdb_parquet_stage::table_at`].
pub fn at_head(contract: &LakehouseTableContract, head: i64) -> anyhow::Result<String> {
    crate::duckdb_parquet_stage::table_at(
        contract.table_name.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(head),
    )
}

/// The table's key: its contract's `current_row_latest` key.
///
/// # Errors
/// Refuses a table that keeps no versions per key.
pub fn table_key(contract: &LakehouseTableContract) -> anyhow::Result<Vec<&'static str>> {
    Ok(contract
        .current_row_latest()
        .with_context(|| format!("{} keeps no versions per key", contract.table_name))?
        .key
        .to_vec())
}

/// Every column but the key, the load's own and those the contract names as `not_content`: what a change is.
///
/// # Errors
/// Refuses a table that keeps no versions per key.
pub fn content_columns(contract: &LakehouseTableContract) -> anyhow::Result<Vec<&'static str>> {
    let key = table_key(contract)?;
    let not_content = contract
        .current_row_latest()
        .map_or(&[][..], |latest| latest.not_content);
    Ok(contract
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| {
            !key.contains(name) && !is_load_column(contract, name) && !not_content.contains(name)
        })
        .collect())
}

/// `c.x IS NOT DISTINCT FROM s.x AND …`.
#[must_use]
pub fn same(columns: &[&str]) -> String {
    columns
        .iter()
        .map(|column| format!("c.{column} IS NOT DISTINCT FROM s.{column}"))
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// `c` is a row of `s`'s key newer than `s` in the contract's order.
///
/// The order is `newest_first` but its last column, which the commit stamps and a staged row has not yet: what a
/// re-derived read that is not current loses to.
///
/// # Errors
/// Refuses a table that keeps no versions per key.
pub fn superseded(contract: &LakehouseTableContract) -> anyhow::Result<String> {
    let latest = contract
        .current_row_latest()
        .with_context(|| format!("{} keeps no versions per key", contract.table_name))?;
    let order = &latest.newest_first[..latest.newest_first.len().saturating_sub(1)];
    let newer = order
        .iter()
        .rev()
        .fold("FALSE".to_owned(), |later, column| {
            format!("(c.{column} > s.{column} OR (c.{column} = s.{column} AND {later}))")
        });
    let key = latest
        .key
        .iter()
        .map(|column| format!("c.{column} IS NOT DISTINCT FROM s.{column}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    Ok(format!("{key} AND {newer}"))
}

/// The query of `columns` of the current rows of `table` among the versions `filter` holds.
///
/// `table` is the table's rows the load compares with: a pass's relation or the table at a pinned
/// head; `None` when it has no snapshot yet, a query of no row over `staged`, which has the table's
/// columns. `filter` is a predicate over the table's columns, such as one part of it.
///
/// # Errors
/// Refuses a table that keeps no versions per key; returns a `DuckDB` failure.
// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
pub(crate) fn current_rows_of(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    table: Option<&str>,
    columns: &[&str],
    staged: &str,
    filter: &str,
) -> anyhow::Result<String> {
    let Some(table) = table else {
        return Ok(format!(
            "SELECT {} FROM {staged} WHERE false",
            columns.join(", ")
        ));
    };
    Ok(contract
        .current_rows_sql_template()
        .with_context(|| format!("{} keeps no versions per key", contract.table_name))?
        .replace("{columns}", &columns.join(", "))
        .replace(
            "{source}",
            &with_contract_columns(stage.connection(), contract, table)?,
        )
        .replace("{filter}", filter))
}

/// Builds `out` from `staged`: the rows whose key is new or whose `compared` columns changed.
///
/// A row is compared with every current row of its key in `table` (the table's rows the load
/// compares with: a pass's relation, `silver_load_pass::PassRows::current`; `None`: it has no
/// snapshot yet). Under a re-derivation (`rederived`), a row whose key has a current row newer in the
/// contract's order is not kept either ([`superseded`]). Returns how many.
///
/// # Errors
/// Refuses a table that keeps no versions per key; returns a `DuckDB` failure.
// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
pub(crate) fn changed_of(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    table: Option<&str>,
    (staged, out): (&str, &str),
    compared: &[&str],
    rederived: bool,
) -> anyhow::Result<u64> {
    let superseded = if rederived && table.is_some() {
        format!(
            "EXISTS (SELECT 1 FROM {out}_current c WHERE {})",
            superseded(contract)?
        )
    } else {
        "FALSE".to_owned()
    };
    let columns = contract
        .columns
        .iter()
        .map(|column| column.name)
        .collect::<Vec<_>>();
    stage
        .connection()
        .execute_batch(
            &CHANGED_SQL
                .replace(
                    "{current}",
                    &current_rows_of(stage, contract, table, &columns, staged, "TRUE")?,
                )
                .replace("{staged}", staged)
                .replace("{out}", out)
                .replace("{matches}", &same(compared))
                .replace("{superseded}", &superseded),
        )
        .with_context(|| {
            format!(
                "DuckDB failed to compare the rows of {}",
                contract.table_name
            )
        })?;
    let count: i64 =
        stage
            .connection()
            .query_row(&format!("SELECT count(*) FROM {out}"), [], |row| row.get(0))?;
    Ok(u64::try_from(count)?)
}

/// Builds `out` from `staged` of an editions table: each group whose list is new or changed.
///
/// Every staged row of each group (`per`) whose list differs from the rows of the group's newest
/// edition in `table` (the table's rows the load compares with: a pass's relation,
/// `silver_load_pass::PassRows::current`; `None`: it has no snapshot yet). Returns how many.
///
/// # Errors
/// Refuses a table that does not append editions and a group whose newest editions tie; returns a
/// `DuckDB` failure.
// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
pub(crate) fn changed_editions_of(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    table: Option<&str>,
    staged: &str,
    out: &str,
) -> anyhow::Result<u64> {
    let LakehouseRowVersions::Editions {
        edition_column,
        newest_first,
        per,
        ..
    } = contract.row_versions
    else {
        anyhow::bail!("{} does not append editions", contract.table_name);
    };
    let columns = contract
        .columns
        .iter()
        .map(|column| column.name)
        .collect::<Vec<_>>();
    let content = columns
        .iter()
        .copied()
        .filter(|name| !per.contains(name) && !is_load_column(contract, name))
        .collect::<Vec<_>>();
    let source = match table {
        Some(table) => with_contract_columns(stage.connection(), contract, table)?,
        None => format!("(SELECT {} FROM {staged} WHERE false)", columns.join(", ")),
    };
    let per_match = per
        .iter()
        .map(|column| format!("r.{column} IS NOT DISTINCT FROM s.{column}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let maxima = (0..newest_first.len())
        .map(|index| format!("max({}) AS m{index}", newest_first[index]))
        .collect::<Vec<_>>()
        .join(", ");
    let order = (0..newest_first.len())
        .map(|index| format!("m{index} DESC NULLS LAST"))
        .collect::<Vec<_>>()
        .join(", ");
    let compared = |side: &str| {
        format!(
            "(SELECT {}, {} FROM {side})",
            per.join(", "),
            content.join(", ")
        )
    };
    let moved = crate::row_fold::changed_keys_sql(
        per,
        &compared(staged),
        &compared(&format!("{out}_current")),
    );
    stage
        .connection()
        .execute_batch(
            &EDITIONS_SQL
                .replace("{moved}", &moved)
                .replace("{source}", &source)
                .replace("{staged}", staged)
                .replace("{out}", out)
                .replace("{per}", &per.join(", "))
                .replace("{edition}", edition_column)
                .replace("{maxima}", &maxima)
                .replace("{order}", &order)
                .replace("{content}", &content.join(", "))
                .replace("{per_match}", &per_match)
                .replace("{columns}", &columns.join(", ")),
        )
        .with_context(|| {
            format!(
                "DuckDB failed to compare the editions of {}",
                contract.table_name
            )
        })?;
    let tied: i64 = stage.connection().query_row(
        &format!(
            "SELECT count(*) FROM (SELECT {} FROM {out}_editions GROUP BY ALL HAVING count(*) > 1)",
            per.join(", ")
        ),
        [],
        |row| row.get(0),
    )?;
    ensure!(
        tied == 0,
        "{} holds editions tied on {newest_first:?} in {tied} group(s), so none is the newest",
        contract.table_name
    );
    let count: i64 =
        stage
            .connection()
            .query_row(&format!("SELECT count(*) FROM {out}"), [], |row| row.get(0))?;
    Ok(u64::try_from(count)?)
}

/// The result checks of the rows a load appends of one object.
///
/// Its unit reports them to Dagster: how many rows there are, how many repeat a key of the table's
/// `(…) unique` quality gate, and how many miss a required column.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ResultChecks {
    /// The rows.
    pub rows: u64,
    /// The rows beyond the first of each key the unique gate names.
    pub duplicate_keys: u64,
    /// The rows with a required column null.
    pub missing_required: u64,
}

/// The columns of the table's `(a, b, …) unique` quality gate.
///
/// # Errors
/// Refuses a table that declares none.
pub fn unique_gate(contract: &LakehouseTableContract) -> anyhow::Result<Vec<&'static str>> {
    contract
        .quality_gates
        .iter()
        .find_map(|gate| {
            gate.strip_suffix(" unique")
                .and_then(|columns| columns.strip_prefix('('))
                .and_then(|columns| columns.strip_suffix(')'))
        })
        .map(|columns| columns.split(", ").collect())
        .with_context(|| format!("{} declares no unique gate", contract.table_name))
}

/// The result checks of `rows`, a staging table of rows of `contract`'s table.
///
/// # Errors
/// Refuses a table that declares no unique gate; returns a `DuckDB` failure.
pub fn result_checks(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rows: &str,
) -> anyhow::Result<ResultChecks> {
    let key = unique_gate(contract)?.join(", ");
    let required = contract
        .columns
        .iter()
        .filter(|column| column.required)
        .map(|column| format!("{} IS NULL", column.name))
        .collect::<Vec<_>>();
    let missing = if required.is_empty() {
        "0".to_owned()
    } else {
        format!("count(*) FILTER (WHERE {})", required.join(" OR "))
    };
    let (rows, duplicate_keys, missing_required): (i64, i64, i64) = stage.connection().query_row(
        &format!("SELECT count(*), count(*) - count(DISTINCT ({key})), {missing} FROM {rows}"),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    Ok(ResultChecks {
        rows: u64::try_from(rows)?,
        duplicate_keys: u64::try_from(duplicate_keys)?,
        missing_required: u64::try_from(missing_required)?,
    })
}

/// The value of the removal column that marks a key removed: the contract's.
pub const REMOVED: &str = REMOVED_MARKER;

/// What a handoff of changes says instead on a row that tells what an ended key last was. It ends no row: the table
/// keeps it, marked [`REMOVED`], when it never held the key.
pub const ENDED: &str = "ended";

/// Builds `out` from `staged` of a newest-per-key table that keeps removal markers.
///
/// `out` holds the keys new or changed against the current rows of `table` (the table's rows the load compares with: a pass's
/// relation, `silver_load_pass::PassRows::current`; `None`: it has no snapshot yet), and, when `complete`, a
/// removal marker per current key the staged rows no longer hold, stamped with this load's object,
/// run and instant. Returns (rows, of them markers).
///
/// # Errors
/// Refuses a table that keeps no versions per key; returns a `DuckDB` failure.
pub fn removal_changes_of(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    table: Option<&str>,
    tables: (&str, &str),
    complete: bool,
    load: (&str, &str, i64),
) -> anyhow::Result<(u64, u64)> {
    removal_changes_in(stage, contract, table, tables, complete, "TRUE", load)
}

/// [`removal_changes_of`] of a load whose object is the whole of one part of the table.
///
/// `within` is a predicate over the table's columns: the staged rows are compared with that part's
/// current rows alone, and a marker goes to each of its keys the object no longer holds. The 실거래
/// load's: an export is one dataset's whole month.
///
/// # Errors
/// Refuses a table that keeps no versions per key; returns a `DuckDB` failure.
pub fn removal_changes_within(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    table: &str,
    tables: (&str, &str),
    within: &str,
    load: (&str, &str, i64),
) -> anyhow::Result<(u64, u64)> {
    removal_changes_in(stage, contract, Some(table), tables, true, within, load)
}

// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
fn removal_changes_in(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    table: Option<&str>,
    tables: (&str, &str),
    complete: bool,
    within: &str,
    load: (&str, &str, i64),
) -> anyhow::Result<(u64, u64)> {
    let (staged, out) = tables;
    let (object_key, snapshot_id, ingested_at_epoch_seconds) = load;
    ensure!(
        !object_key.contains('\'') && !snapshot_id.contains('\''),
        "a load identity holds a quote"
    );
    let columns = contract
        .columns
        .iter()
        .map(|column| column.name)
        .collect::<Vec<_>>();
    let key = table_key(contract)?;
    let removal = removal_column(contract);
    let markers = columns
        .iter()
        .map(|column| match *column {
            name if removal == Some(name) => format!("'{REMOVED}' AS {name}"),
            "source_snapshot_id" => format!("'{snapshot_id}' AS source_snapshot_id"),
            "ingested_at_utc" => {
                format!("to_timestamp({ingested_at_epoch_seconds}) AS ingested_at_utc")
            }
            "source_record_id" => format!("'{object_key}' AS source_record_id"),
            other => format!("c.{other}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    stage
        .connection()
        .execute_batch(
            &REMOVALS_SQL
                .replace(
                    "{current}",
                    &current_rows_of(stage, contract, table, &columns, staged, within)?,
                )
                .replace("{staged}", staged)
                .replace("{out}", out)
                .replace(
                    "{key_c}",
                    &key.iter()
                        .map(|k| format!("c.{k}"))
                        .collect::<Vec<_>>()
                        .join(", "),
                )
                .replace("{key}", &key.join(", "))
                .replace("{key_matches}", &same(&key))
                .replace("{content_matches}", &same(&content_columns(contract)?))
                .replace("{complete}", if complete { "true" } else { "false" })
                .replace("{columns}", &columns.join(", "))
                .replace("{marker_columns}", &markers),
        )
        .with_context(|| {
            format!(
                "DuckDB failed to compare the rows of {}",
                contract.table_name
            )
        })?;
    let (rows, markers): (i64, i64) = stage.connection().query_row(
        &format!(
            "SELECT count(*), count(*) FILTER (WHERE {}) FROM {out}",
            removed(contract)
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok((u64::try_from(rows)?, u64::try_from(markers)?))
}

#[cfg(test)]
mod tests;
