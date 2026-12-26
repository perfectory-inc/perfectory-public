//! Read-only SQL over the lakehouse for the asset checks (contract_judge.py). Each query names its table
//! and reads its rows as `{source}`: the table at the snapshot asked, or at `main`'s head from the
//! catalog's history, so the answer says which snapshot it counted. `{table}` is the table as it is,
//! for what belongs to the table rather than to a snapshot: its current schema, which a column added
//! after the newest snapshot is part of (a snapshot's own schema lacks it,
//! measured 2026-11-19 on five Silver tables and `row_state`). One run attaches the catalog once for
//! every query on stdin.
//!
//! stdin: one JSON object per line, `{"table": "<namespace>.<name>", "sql": "... {source} | {table}
//! ...", "snapshot_id": <optional>}`.
//! `{current}` is the table's current rows at that snapshot: its current table at
//! the snapshot whose rows are the table's there, with the rows this run's candidate added when the
//! snapshot is the candidate's; the table itself when it keeps no versions per key.
//! A versioned table's history is never ranked in its place (fail-closed, coordinator 2026-12-18):
//! when its current table stands at no such snapshot the answer says `"held"` (why) and no rows,
//! and the SQL is not run.
//! Answers, in the file `--answers` names (`answers_file`; stdout is the process's log): one JSON
//! object per query, in the order asked: `{"table", "snapshot_id", "rows": [{...}]}`;
//! `"absent": true` and no rows when the catalog has no such table (the SQL is not run); `snapshot_id`
//! null when the table has no snapshot yet (the SQL reads it as it is). A query `DuckDB` refuses, or a
//! table the catalog refuses the caller, answers `"error"`, and the run goes on to the next.
//!
//! The work directory is `FOUNDATION_PLATFORM_LAKEHOUSE_QUERY_WORK` (the calling job's state):
//! `DuckDB` spills there past its share of what the calling unit may still hold (`open_engine`).

use std::io::BufRead as _;
use std::path::Path;

use anyhow::{bail, Context};
use foundation_publisher_silver::duckdb_parquet_stage::current_rows_at;
use lakehouse_infrastructure::iceberg_rest_catalog::CurrentRowsAt;
use serde::{Deserialize, Serialize};

use crate::answers_file::{Answers, AnswersFile};
use crate::lakehouse_reader::{source, LakehouseReader};
use foundation_shared_kernel::settings;

const WORK_ENV: &str = foundation_shared_kernel::settings::names::LAKEHOUSE_QUERY_WORK;
const SOURCE: &str = "{source}";
const TABLE: &str = "{table}";
const CURRENT: &str = "{current}";

#[derive(Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Query {
    table: String,
    sql: String,
    #[serde(default)]
    snapshot_id: Option<i64>,
}

#[derive(Debug, Default, Eq, PartialEq, Serialize)]
struct Answer {
    table: String,
    snapshot_id: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    absent: bool,
    rows: Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    /// Why `{current}` was not read: the table's current table is not built.
    #[serde(skip_serializing_if = "Option::is_none")]
    held: Option<String>,
}

fn query(line: &str) -> anyhow::Result<Option<Query>> {
    if line.trim().is_empty() {
        return Ok(None);
    }
    let query: Query =
        serde_json::from_str(line).with_context(|| format!("not a query line: {line:?}"))?;
    let valid = query.table.matches('.').count() == 1
        && query
            .table
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
    if !valid {
        bail!(
            "expected a table `<namespace>.<name>`, got {:?}",
            query.table
        );
    }
    if ![SOURCE, TABLE, CURRENT]
        .iter()
        .any(|placeholder| query.sql.contains(placeholder))
    {
        bail!(
            "the query of {} reads none of {SOURCE}, {TABLE} and {CURRENT}",
            query.table
        );
    }
    Ok(Some(query))
}

/// The SQL `DuckDB` runs: `{source}` is the table at `snapshot`, `{table}` the table as it is, and
/// `{current}` its current rows: its current table where it stands at `snapshot` (`current`), with
/// what a candidate made of it, as it is, every row of it being current; the contract's rule over
/// the table itself when it has no snapshot yet (no row); and the table when it keeps no versions
/// per key.
fn statement(
    query: &Query,
    snapshot: Option<i64>,
    current: Option<&CurrentRowsAt>,
) -> anyhow::Result<String> {
    let at = source(&query.table, snapshot)?;
    let current_rows = if query.sql.contains(CURRENT) {
        let contract =
            lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(&query.table);
        match contract.and_then(|contract| {
            Some((
                contract,
                contract.current_table()?,
                contract.current_rows_sql_template()?,
            ))
        }) {
            None => format!("(SELECT * FROM {at})"),
            Some((contract, kept, template)) => {
                let rows = match (snapshot, current) {
                    (Some(snapshot), Some(current)) => kept.current_table_rows_sql(
                        &current_rows_at(contract, snapshot, current)?,
                        &["*"],
                        "TRUE",
                    ),
                    (None, _) => template
                        .replace("{columns}", "*")
                        .replace("{filter}", "TRUE")
                        .replace(SOURCE, &at),
                    (Some(snapshot), None) => bail!(
                        "{}",
                        unbuilt(kept.table_name.as_str(), &query.table, snapshot)
                    ),
                };
                format!("({rows})")
            }
        }
    } else {
        String::new()
    };
    Ok(query
        .sql
        .replace(CURRENT, &current_rows)
        .replace(SOURCE, &at)
        .replace(TABLE, &source(&query.table, None)?))
}

/// Why `{current}` of `table` at `snapshot` is not read: its current table `kept` stands there at
/// no snapshot.
fn unbuilt(kept: &str, table: &str, snapshot: i64) -> String {
    format!("current-table-unbuilt {kept} (table {table} snapshot {snapshot})")
}

pub(crate) async fn run(file: AnswersFile) -> anyhow::Result<()> {
    // Every line first: the lock on stdin is not held across a catalog call.
    let mut queries = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let line = line.context("failed to read the queries from stdin")?;
        queries.extend(query(&line)?);
    }
    let mut answers = Answers::open(&file)?;
    let reader = LakehouseReader::open(Path::new(&settings::required(WORK_ENV)?)).await?;
    for asked in queries {
        let mut answer = Answer {
            table: asked.table.clone(),
            ..Answer::default()
        };
        // A table the catalog refuses this lane (no grant) answers its error like a failed read: the
        // caller judges it, and the run goes on to the next.
        match asked.snapshot_id {
            Some(snapshot) => answer.snapshot_id = Some(snapshot),
            None => match reader
                .main_snapshot(
                    foundation_publisher_core::lakehouse_catalog::contract_table(&asked.table)?,
                )
                .await
            {
                Ok(None) => answer.absent = true,
                Ok(Some(snapshot)) => answer.snapshot_id = snapshot,
                Err(error) => answer.error = Some(format!("{error:#}")),
            },
        }
        // The current table read for `{current}`, where it stands at the snapshot answered.
        let mut current = None;
        if let (true, Some(snapshot), Some(contract)) = (
            asked.sql.contains(CURRENT) && !answer.absent && answer.error.is_none(),
            answer.snapshot_id,
            lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(&asked.table),
        ) {
            match (
                reader.current_rows(contract, snapshot).await,
                contract.current_table(),
            ) {
                (Ok(None), Some(kept)) => {
                    answer.held = Some(unbuilt(kept.table_name.as_str(), &asked.table, snapshot));
                }
                (Ok(at), _) => current = at,
                (Err(error), _) => answer.error = Some(format!("{error:#}")),
            }
        }
        if !answer.absent && answer.error.is_none() && answer.held.is_none() {
            match statement(&asked, answer.snapshot_id, current.as_ref())
                .and_then(|sql| reader.json_rows(&sql))
            {
                Ok(rows) => answer.rows = rows,
                Err(error) => answer.error = Some(format!("{error:#}")),
            }
        }
        answers.write(&answer)?;
    }
    answers.finish()
}

#[cfg(test)]
mod tests {
    use super::{query, statement, Answer, CurrentRowsAt, Query};

    #[test]
    fn a_line_is_one_table_and_a_query_that_reads_it() -> anyhow::Result<()> {
        assert_eq!(
            query(r#"{"table": "silver.parcels", "sql": "SELECT count(*) AS n FROM {source}"}"#)?,
            Some(Query {
                table: "silver.parcels".to_owned(),
                sql: "SELECT count(*) AS n FROM {source}".to_owned(),
                snapshot_id: None,
            })
        );
        assert_eq!(query("  ")?, None);
        for bad in [
            r#"{"table": "parcels", "sql": "SELECT 1 FROM {source}"}"#,
            r#"{"table": "silver.Parcels", "sql": "SELECT 1 FROM {source}"}"#,
            r#"{"table": "silver.p; DROP", "sql": "SELECT 1 FROM {source}"}"#,
            r#"{"table": "silver.parcels", "sql": "SELECT 1"}"#,
            r#"{"table": "silver.parcels", "sql": "SELECT 1 FROM tables"}"#,
            r#"{"table": "silver.parcels", "sql": "SELECT 1 FROM {source}", "extra": 1}"#,
            "not json",
        ] {
            assert!(query(bad).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn the_source_is_the_table_at_its_snapshot_or_as_it_is() -> anyhow::Result<()> {
        let asked = Query {
            table: "silver.parcels".to_owned(),
            sql: "DESCRIBE SELECT * FROM {source}".to_owned(),
            snapshot_id: None,
        };
        assert_eq!(
            statement(&asked, Some(42), None)?,
            "DESCRIBE SELECT * FROM (SELECT * FROM lakehouse.silver.parcels AT (VERSION => 42))"
        );
        assert_eq!(
            statement(&asked, None, None)?,
            "DESCRIBE SELECT * FROM lakehouse.silver.parcels"
        );
        let schema = Query {
            sql: "DESCRIBE {table}".to_owned(),
            ..asked
        };
        assert_eq!(
            statement(&schema, Some(42), None)?,
            "DESCRIBE lakehouse.silver.parcels",
            "the table's current schema, whatever snapshot is answered"
        );
        Ok(())
    }

    #[test]
    fn a_versioned_table_is_read_through_its_current_table_and_never_its_history(
    ) -> anyhow::Result<()> {
        let asked = Query {
            table: "silver.land_use_plan".to_owned(),
            sql: "SELECT count(*) AS n FROM {current}".to_owned(),
            snapshot_id: None,
        };
        let kept = CurrentRowsAt {
            current: Some(7),
            batches: Vec::new(),
        };
        let read = statement(&asked, Some(42), Some(&kept))?;
        assert!(
            read.contains("silver.land_use_plan__current AT (VERSION => 7)")
                && !read.contains("silver.land_use_plan AT")
                && !read.contains("OVER ("),
            "{read}"
        );
        // At a candidate: the current table of the snapshot it was made on, and only the files the
        // candidate's batches name, ranked once.
        let candidate = CurrentRowsAt {
            batches: vec!["0123456789abcdef0123".to_owned()],
            ..kept
        };
        let read = statement(&asked, Some(42), Some(&candidate))?;
        assert!(
            read.contains("silver.land_use_plan__current AT (VERSION => 7)")
                && read.contains(
                    "silver.land_use_plan AT (VERSION => 42) \
                     WHERE ends_with(filename, '-0123456789abcdef.parquet')"
                )
                && read.matches("OVER (").count() == 1,
            "{read}"
        );
        let refused = statement(&asked, Some(42), None)
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(
            refused.starts_with("current-table-unbuilt silver.land_use_plan__current"),
            "{refused}"
        );
        Ok(())
    }

    #[test]
    fn an_absent_table_says_so_and_an_answer_leaves_out_what_it_lacks() -> anyhow::Result<()> {
        let absent = Answer {
            table: "silver.parcels".to_owned(),
            absent: true,
            ..Answer::default()
        };
        assert_eq!(
            serde_json::to_string(&absent)?,
            r#"{"table":"silver.parcels","snapshot_id":null,"absent":true,"rows":[]}"#
        );
        let read = Answer {
            table: "silver.parcels".to_owned(),
            snapshot_id: Some(7),
            rows: vec![serde_json::json!({"n": 3})],
            ..Answer::default()
        };
        assert_eq!(
            serde_json::to_string(&read)?,
            r#"{"table":"silver.parcels","snapshot_id":7,"rows":[{"n":3}]}"#
        );
        Ok(())
    }
}
