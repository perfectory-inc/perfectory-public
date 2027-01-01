//! The counts a load's [`RowAccount`] is made of, in `DuckDB`.
//!
//! One place that groups rows as the table's `contract_rows_by_sido` check does
//! ([`RowAccount::group_sql`]) and reads a relation's current rows by the table's own query, so a
//! load counts its rows the way the check will count the table.

use std::collections::BTreeMap;

use anyhow::Context;
use chrono::{NaiveDate, TimeDelta, Utc};
use duckdb::{Connection, Row};
use lakehouse::{
    data_commit::row_account::UNREAD_VALUES, data_commit::Cells, data_commit::Reason,
    data_commit::RowAccount, data_commit::Said, data_commit::StagedFile, data_commit::Unit,
    data_commit::Unkept,
};
use lakehouse_domain::{
    LakehouseTableContract, CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE,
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
    let current = contract.current_rows_sql_template().map_or_else(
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
/// The table's rows at the head are `head` (a FROM item; `None` for a table with no snapshot): a table that keeps a current row per
/// key has the head's current rows of the files' keys replaced, one that keeps every row nothing.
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
    let replaces = match (head, contract.current_row_latest()) {
        (Some(table), Some(latest)) => {
            let key = latest.key.join(", ");
            let covered = format!("({key}) IN (SELECT ({key}) FROM {rows})");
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

/// The columns that say the day a row is as of, the first a table has: the month or day its value is of, the
/// day the provider wrote on it, the release it came in, the day that release is named by.
const AS_OF: [(&str, &str); 8] = [
    ("base_year_month", "base_year_month"),
    ("base_month", "base_year || lpad(base_month, 2, '0')"),
    ("use_ym", "use_ym"),
    ("base_date", "base_date"),
    ("data_reference_date", "data_reference_date"),
    ("vintage", "vintage"),
    ("valid_from_utc", "left(CAST(valid_from_utc AS VARCHAR), 7)"),
    ("source_snapshot_id", "source_snapshot_id"),
];

/// Adds to `account` what `rows` hold, a FROM item of `contract`'s columns with every row a load read.
///
/// That is the newest day of each group, and the cells of each number or day the table keeps beside its text
/// (`area_m2`, `area_m2_raw`).
///
/// # Errors
/// `DuckDB` fails.
pub fn add_held(
    connection: &Connection,
    contract: &LakehouseTableContract,
    rows: &str,
    account: &mut RowAccount,
) -> anyhow::Result<()> {
    let has = |name: &str| contract.columns.iter().any(|column| column.name == name);
    let day = AS_OF
        .iter()
        .find(|(column, _)| has(column))
        .map_or("CAST(NULL AS VARCHAR)", |(_, day)| *day);
    let beside_text: Vec<(&str, &str)> = contract
        .columns
        .iter()
        .filter(|column| column.logical_type != "string" && has(&format!("{}_raw", column.name)))
        .map(|column| (column.name, column.logical_type))
        .collect();
    let counts = beside_text
        .iter()
        .map(|(name, logical_type)| {
            let text = format!("nullif(trim({name}_raw), '')");
            // A number a rule places nowhere (층 0) was read; a day has no such rule.
            let read = if *logical_type == "date" {
                "false".to_owned()
            } else {
                format!("coalesce(TRY_CAST({text} AS DOUBLE) >= 0, false)")
            };
            format!(", count({text}), count({text}) FILTER (WHERE {name} IS NULL AND NOT {read})")
        })
        .collect::<Vec<_>>()
        .concat();
    let mut statement = connection
        .prepare(&format!(
            "SELECT {} AS g, {day} AS day{counts} FROM {rows} GROUP BY ALL",
            account.group_sql()
        ))
        .context("DuckDB could not count what the rows of an account hold")?;
    let today = (Utc::now() + TimeDelta::hours(9)).date_naive();
    let mut found = statement.query([])?;
    while let Some(row) = found.next()? {
        let group: String = row.get(0)?;
        if let Some(day) = row
            .get::<_, Option<String>>(1)?
            .and_then(|cell| day_of(&cell, today))
        {
            account.as_of(&group, &day);
        }
        let cells = beside_text
            .iter()
            .enumerate()
            .map(|(at, (name, _))| Ok(((*name).to_owned(), cells_at(row, 2 + 2 * at)?)))
            .collect::<anyhow::Result<_>>()?;
        account.cells(&cells);
    }
    Ok(())
}

/// Of each column of `relation` that holds a `value` beside the `text` it was read from, the cells written and those
/// that gave no value. The column keeps the value alone.
///
/// # Errors
/// `DuckDB` fails.
pub fn read_cells(
    connection: &Connection,
    relation: &str,
) -> anyhow::Result<BTreeMap<String, Cells>> {
    let names: Vec<String> = connection
        .prepare(&format!(
            "SELECT column_name FROM (DESCRIBE {relation}) \
             WHERE regexp_full_match(column_type, 'STRUCT\\(\"?value\"? .+, \"?text\"? VARCHAR\\)')"
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    if names.is_empty() {
        return Ok(BTreeMap::new());
    }
    let each = |of: fn(&String) -> String| names.iter().map(of).collect::<Vec<_>>().join(", ");
    let counts = each(|name| {
        format!("count({name}.text), count({name}.text) FILTER (WHERE {name}.value IS NULL)")
    });
    let mut statement = connection.prepare(&format!("SELECT {counts} FROM {relation}"))?;
    let mut found = statement.query([])?;
    let row = found.next()?.context("a count is one row")?;
    let cells = names
        .iter()
        .enumerate()
        .map(|(at, name)| Ok((name.clone(), cells_at(row, 2 * at)?)))
        .collect::<anyhow::Result<_>>()?;
    let values = each(|name| format!("{name}.value AS {name}"));
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {relation} AS SELECT * REPLACE ({values}) FROM {relation}"
        ))
        .with_context(|| format!("DuckDB could not keep the values of {relation}"))?;
    Ok(cells)
}

/// The cells written that column `at` counts, and those that gave no value, the column after it.
fn cells_at(row: &Row<'_>, at: usize) -> anyhow::Result<Cells> {
    Ok(Cells {
        written: u64::try_from(row.get::<_, i64>(at)?)?,
        unread: u64::try_from(row.get::<_, i64>(at + 1)?)?,
    })
}

/// The month or day `cell` says, `YYYY-MM` or `YYYY-MM-DD`; none when it says none, or one after `today`: the
/// table keeps its newest day, so a mistyped year would stay on it.
fn day_of(cell: &str, today: NaiveDate) -> Option<String> {
    let digits: String = cell.chars().filter(char::is_ascii_digit).collect();
    let day = match digits.len() {
        6 => format!("{}-{}", &digits[..4], &digits[4..]),
        8 => format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..]),
        _ => return None,
    };
    let first = NaiveDate::parse_from_str(&format!("{day}-01")[..10], "%Y-%m-%d").ok()?;
    (first <= today).then_some(day)
}

/// What an export's `summary` says of the rows it read: the ones it did not write, each under its reason, and the
/// cells no value was read from ([`UNREAD_VALUES`], of an export that reads any).
///
/// Its `rejected_row_reasons` (a reason-to-rows object every export gives), with no code to read a
/// 시도 from (a rejected row's code is what could not be read).
///
/// # Errors
/// The summary counts more rejected rows (`rejected_row_count` or `rejected_rows`) than its
/// reasons explain, or a reason's rows or a column's cells are not a count.
pub fn said_of_summary(summary: &serde_json::Value) -> anyhow::Result<Said> {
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
    let cells = match summary.get(UNREAD_VALUES) {
        Some(cells) => serde_json::from_value(cells.clone())
            .with_context(|| format!("the export's {UNREAD_VALUES} are not counts per column"))?,
        None => BTreeMap::new(),
    };
    Ok(Said { unkept, cells })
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
