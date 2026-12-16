//! The counts a load's [`RowAccount`] is made of, in `DuckDB`.
//!
//! Root ADR-0609, 2026-12-16 addendum 3: one place that groups rows as the table's `contract_rows_by_sido` check does
//! ([`RowAccount::group_sql`]) and reads a relation's current rows by the table's own query, so a
//! load counts its rows the way the check will count the table.

use std::collections::BTreeMap;

use anyhow::Context;
use duckdb::Connection;
use foundation_publisher_core::lakehouse_data_commit::{
    Reason, RowAccount, StagedFile, Unit, Unkept,
};
use lakehouse_domain::{
    LakehouseEditionRead, LakehouseRowVersions, LakehouseTableContract, CURRENT_ROWS_COLUMNS,
    CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE,
};

/// {group: rows} of `relation` (a FROM item), grouped as `account` groups.
///
/// # Errors
/// `DuckDB` fails.
pub fn rows_by_group(
    connection: &Connection,
    relation: &str,
    account: &RowAccount,
) -> anyhow::Result<BTreeMap<String, u64>> {
    grouped(
        connection,
        &format!(
            "SELECT {} AS g, count(*) AS n FROM {relation} GROUP BY 1",
            account.group_sql()
        ),
    )
}

/// {group: rows} of the current rows of `relation`, read as `contract`'s table (its current rows
/// query, predicate included; every row of a table that keeps no versions), among the keys
/// `filter` keeps.
///
/// # Errors
/// `DuckDB` fails.
pub fn current_by_group(
    connection: &Connection,
    contract: &LakehouseTableContract,
    relation: &str,
    filter: &str,
    account: &RowAccount,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let group = format!("{} AS g", account.group_sql());
    let current = contract.current_rows_template().map_or_else(
        || format!("SELECT {group} FROM {relation} WHERE {filter}"),
        |template| {
            template
                .replace(CURRENT_ROWS_COLUMNS, &group)
                .replace(CURRENT_ROWS_SOURCE, relation)
                .replace(CURRENT_ROWS_FILTER, filter)
        },
    );
    grouped(
        connection,
        &format!("SELECT g, count(*) AS n FROM ({current}) GROUP BY 1"),
    )
}

/// What the rows a load appends stand in for.
#[derive(Clone, Copy, Debug)]
pub enum Replaces<'a> {
    /// Every current row: the load's rows are the whole table afterwards.
    All,
    /// The current rows of `table` (the table's rows at the head) among the keys `covered` keeps.
    CurrentOf {
        /// The table's rows, a FROM item.
        table: &'a str,
        /// A predicate on the key columns.
        covered: &'a str,
    },
    /// Nothing: the rows are new to a table that keeps every row, or to an empty table.
    Nothing,
}

/// The account of `rows` (a FROM item of the table's columns) appended to `contract`'s table.
///
/// Every row read, those of them that are not current among themselves (another row of the key
/// won) dropped as duplicate keys, and the current rows they stand in for (`replaces`).
///
/// # Errors
/// `DuckDB` fails.
pub fn release_account(
    connection: &Connection,
    contract: &LakehouseTableContract,
    rows: &str,
    replaces: Replaces<'_>,
) -> anyhow::Result<RowAccount> {
    let mut account = match replaces {
        Replaces::All => RowAccount::replacing_all_of(Unit::Rows, contract),
        _ => RowAccount::changing_of(Unit::Rows, contract),
    };
    let read = rows_by_group(connection, rows, &account)?;
    let kept = current_by_group(connection, contract, rows, "TRUE", &account)?;
    let lost: BTreeMap<String, u64> = read
        .iter()
        .map(|(group, rows)| {
            (
                group.clone(),
                rows.saturating_sub(kept.get(group).copied().unwrap_or(0)),
            )
        })
        .collect();
    account
        .read_all(&read)
        .dropped_all(Reason::DUPLICATE_KEY, &lost);
    if let Replaces::CurrentOf { table, covered } = replaces {
        let held = current_by_group(connection, contract, table, covered, &account)?;
        account.replaced_all(&held);
    }
    Ok(account)
}

/// The account of the staged `files` appended to `contract`'s table.
///
/// The table's rows at the head are `head` (a FROM item; `None` for a table with no snapshot): a
/// table that keeps a current row per key has the head's current rows of the files' keys replaced,
/// one of editions read newest first those of the files' groups, one that keeps every row nothing.
///
/// # Errors
/// `DuckDB` fails.
pub fn staged_account(
    connection: &Connection,
    contract: &LakehouseTableContract,
    files: &[StagedFile],
    head: Option<&str>,
) -> anyhow::Result<RowAccount> {
    if files.is_empty() {
        return Ok(RowAccount::changing_of(Unit::Rows, contract));
    }
    let paths = files
        .iter()
        .map(|file| {
            format!(
                "'{}'",
                file.local_path
                    .to_string_lossy()
                    .replace('\\', "/")
                    .replace('\'', "''")
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let rows = format!("read_parquet([{paths}])");
    // What the files' rows stand in for: the head's current rows of the keys they hold (a table
    // that keeps a current row per key), or of the groups they hold an edition of (a table of
    // editions read newest first: its newest load, so an edition appended again replaces the load
    // before it, 2026-12-16); nothing in a table that keeps every row.
    let covers = match contract.row_versions {
        LakehouseRowVersions::LatestPerKey(latest) => Some(latest.key),
        LakehouseRowVersions::Editions {
            per,
            read: LakehouseEditionRead::Newest,
            ..
        } => Some(per),
        _ => None,
    };
    let replaces = match (head, covers) {
        (Some(table), Some(key)) => {
            let key = key.join(", ");
            let covered = if key.is_empty() {
                "TRUE".to_owned()
            } else {
                format!("({key}) IN (SELECT ({key}) FROM {rows})")
            };
            return release_account(
                connection,
                contract,
                &rows,
                Replaces::CurrentOf {
                    table,
                    covered: &covered,
                },
            );
        }
        _ => Replaces::Nothing,
    };
    release_account(connection, contract, &rows, replaces)
}

/// The rows an export's `summary` says it read and did not write, each under its reason.
///
/// Its `rejected_row_reasons` (a reason-to-rows object every export gives), with no code to read a
/// 시도 from (a rejected row's code is what could not be read).
///
/// # Errors
/// The summary counts more rejected rows (`rejected_row_count` or `rejected_rows`) than its
/// reasons explain, or a reason's rows are not a count.
pub fn unkept_of_summary(summary: &serde_json::Value) -> anyhow::Result<Vec<Unkept>> {
    let mut unkept = Vec::new();
    if let Some(reasons) = summary["rejected_row_reasons"].as_object() {
        for (reason, rows) in reasons {
            let rows = rows
                .as_u64()
                .with_context(|| format!("the export's {reason} rows are not a count"))?;
            if rows > 0 {
                unkept.push(Unkept {
                    code: None,
                    reason: Reason::named(reason),
                    rows,
                });
            }
        }
    }
    let explained: u64 = unkept.iter().map(|rows| rows.rows).sum();
    let rejected = summary["rejected_row_count"]
        .as_u64()
        .or_else(|| summary["rejected_rows"].as_u64())
        .unwrap_or(0);
    anyhow::ensure!(
        rejected == explained,
        "the export rejected {rejected} rows and names reasons for {explained}"
    );
    Ok(unkept)
}

fn grouped(connection: &Connection, sql: &str) -> anyhow::Result<BTreeMap<String, u64>> {
    let mut statement = connection
        .prepare(sql)
        .context("DuckDB could not count the rows of an account")?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()
        .context("DuckDB failed to count the rows of an account")?;
    rows.into_iter()
        .map(|(group, rows)| Ok((group, u64::try_from(rows)?)))
        .collect()
}

#[cfg(test)]
mod tests;
