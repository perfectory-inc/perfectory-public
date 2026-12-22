//! Keeps a versioned table's current table at its parent's head, after the publisher's commit.
//!
//! The current table is `<table>__current` (SSOT item 2): the keys the parent's
//! commit touched are chosen again by the contract's rule, every other current row stays as it is.
//!
//! - A commit while the current table stands at the commit's parent: the touched keys are those of
//!   the commit's staged files (still on the disk of the run that staged them). Their current rows
//!   are the rule over their rows in the current table and in those files, which is the rule over
//!   their whole history (every older version is outranked by a current row or by a removal). The
//!   current table drops those keys' rows and takes the new ones.
//! - A published candidate, or commits it missed that only appended: the same, their rows read from
//!   the files their batches name (`duckdb_parquet_stage::appended_rows`).
//! - Its first build, or any other commit it missed: every key, from the parent's rows at the head,
//!   then the same replacement.
//!
//! Rows too many to rank at once are chosen one part of the key at a time (`chosen_rows`).
//!
//! The run's lane writes both tables, one run at a time (its Dagster pool), so the
//! current table has one writer.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure, Context};
use duckdb::Connection;
use foundation_publisher_core::lakehouse_data_commit::{Answer, Appended, CurrentRows, TableShape};
use lakehouse_domain::{ComputedCurrentTable, LakehouseTableContract};

use crate::chosen_rows::{count, sql_path, ChosenRows, ROWS_AT_ONCE};
use crate::duckdb_parquet_stage::{
    appended_rows, create_contract_table, sql_columns, table_at, DuckDbParquetStage, LakehouseRead,
    LAKEHOUSE_CATALOG,
};

/// How many times the history's own size a first build needs free on the stage's disk: its rows
/// copied once, one part of them copied again to split it further, and the answer, which grows as the
/// copies it is chosen from are removed. The largest history of January's first fills
/// (`silver.land_use_plan`, 5.6 GB) takes a quarter of a 50 GiB task disk.
const ROOM_FACTOR: u64 = 2;

/// The `DuckDB` keeper of current tables the publisher registers.
pub struct DuckDbCurrentRows;

#[async_trait::async_trait]
impl CurrentRows for DuckDbCurrentRows {
    async fn follow(
        &self,
        parent: &LakehouseTableContract,
        current: &LakehouseTableContract,
        head: i64,
        appended: Option<&Appended>,
        history_bytes: Option<u64>,
    ) -> anyhow::Result<()> {
        let (parent, current) = (*parent, *current);
        let appended = appended.cloned();
        tokio::task::spawn_blocking(move || {
            follow(&parent, &current, head, appended.as_ref(), history_bytes)
        })
        .await?
    }

    async fn compute(
        &self,
        computed: &ComputedCurrentTable,
        pins: &[(String, i64)],
        today: &str,
        group: &str,
        shape: &TableShape,
        held: Option<i64>,
    ) -> anyhow::Result<Answer> {
        let (computed, pins, today, group, shape) = (
            *computed,
            pins.to_vec(),
            today.to_owned(),
            group.to_owned(),
            shape.clone(),
        );
        tokio::task::spawn_blocking(move || compute(&computed, &pins, &today, &group, &shape, held))
            .await?
    }
}

/// The batch of `gold.number_without_place`.
const NUMBER_WITHOUT_PLACE_SQL: &str = include_str!("number_without_place.sql");

/// The batch a computed current table is named by (`ComputedCurrentTable::compute`): the publisher
/// holds each, written by the stage that owns its meaning.
fn compute_batch(name: &str) -> anyhow::Result<String> {
    Ok(match name {
        "legal_dong_code_current" => crate::legal_dong_code_change_stage::code_current_compute(),
        "number_without_place" => NUMBER_WITHOUT_PLACE_SQL.to_owned(),
        other => bail!("no computed current table is named {other}"),
    })
}

/// [`CurrentRows::compute`]: the batch over its inputs read at `pins` and `today`, then its result
/// staged unless the table holds it already at `held`.
#[allow(clippy::literal_string_with_formatting_args)] // `{today}` and `{<input>}` are the batch's own placeholders.
fn compute(
    computed: &ComputedCurrentTable,
    pins: &[(String, i64)],
    today: &str,
    group: &str,
    shape: &TableShape,
    held: Option<i64>,
) -> anyhow::Result<Answer> {
    ensure!(
        today.len() == 8 && today.bytes().all(|byte| byte.is_ascii_digit()),
        "the day {today:?} is not YYYYMMDD"
    );
    let mut batch = compute_batch(computed.compute)?.replace("{today}", today);
    for (input, pin) in pins {
        // Each pin is the input's head this run resolved a moment before.
        let pin = lakehouse_infrastructure::SnapshotPin::head(*pin);
        batch = batch.replace(&format!("{{{input}}}"), &table_at(input, pin)?);
    }
    for input in computed.inputs {
        ensure!(
            !batch.contains(&format!("{{{input}}}")),
            "{input} was not pinned"
        );
    }
    let stage = DuckDbParquetStage::open_reading_lakehouse(
        &std::env::temp_dir(),
        &LakehouseRead::from_env()?,
    )?;
    let connection = stage.connection();
    let table = computed.contract.table_name;
    let columns: Vec<&str> = computed
        .contract
        .columns
        .iter()
        .map(|column| column.name)
        .collect();
    let projection = columns.join(", ");
    connection.execute_batch(&batch)?;
    create_contract_table(connection, computed.contract, "foundation_next")?;
    connection.execute_batch(&format!(
        "INSERT INTO foundation_next ({projection}) SELECT {projection} FROM {};",
        computed.result
    ))?;
    // An answer the table already holds is not written again: a reader pins the table's snapshot,
    // and a new snapshot of the same rows (each day the answer did not change) would rebuild every
    // reader (SSOT item 1: the place-id release rebuilds both units when its pin moves).
    let rows = rows_by_group(connection, "foundation_next", group)?;
    if let Some(column) = computed.counted_by {
        let counts = rows_by_group(
            connection,
            "foundation_next",
            &format!("{group} || ' ' || {column}"),
        )?;
        tracing::info!("current-table-count table={table} {counts:?}");
    }
    let answer = digest(connection, "foundation_next", &columns)?;
    let unchanged = match held {
        Some(held) => {
            let held = lakehouse_infrastructure::SnapshotPin::head(held);
            digest(connection, &table_at(table.as_str(), held)?, &columns)? == answer
        }
        None => false,
    };
    tracing::info!(
        "current-table-compute table={table} rows={} digest={} unchanged={unchanged}",
        answer.0,
        answer.1
    );
    let files = if unchanged {
        None
    } else if answer.0 == 0 {
        Some(Vec::new())
    } else {
        let query = format!(
            "SELECT * FROM foundation_next ORDER BY {}",
            computed.contract.sort_order.join(", ")
        );
        Some(vec![stage.write(shape, &query, "computed")?])
    };
    Ok(Answer {
        rows,
        files,
        stage: Box::new(stage),
    })
}

/// The rows of `relation` per `group` (the SQL of a row's group).
fn rows_by_group(
    connection: &Connection,
    relation: &str,
    group: &str,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {group}, count(*) FROM {relation} GROUP BY 1"
    ))?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    rows.map(|row| {
        let (group, rows) = row?;
        Ok((group, u64::try_from(rows)?))
    })
    .collect()
}

/// The row count and content digest of `relation` over `columns` (the shadow's comparison).
fn digest(
    connection: &Connection,
    relation: &str,
    columns: &[&str],
) -> anyhow::Result<(i64, String)> {
    let values = columns
        .iter()
        .map(|column| format!("CAST({column} AS VARCHAR)"))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(connection.query_row(
        &format!(
            "SELECT count(*), CAST(coalesce(sum(CAST(hash({values}) AS HUGEINT)), 0) AS VARCHAR) \
             FROM {relation}"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

/// [`CurrentRows::follow`], on a stage that attaches the catalog read-write.
fn follow(
    parent: &LakehouseTableContract,
    current: &LakehouseTableContract,
    head: i64,
    appended: Option<&Appended>,
    history_bytes: Option<u64>,
) -> anyhow::Result<()> {
    let latest = parent
        .current_row_latest()
        .with_context(|| format!("{} keeps no versions per key", parent.table_name))?;
    let stage = DuckDbParquetStage::open_keeping_current_tables(
        &std::env::temp_dir(),
        &LakehouseRead::from_env()?,
    )?;
    let connection = stage.connection();
    let names = sql_columns(parent);
    let columns: Vec<&str> = names.iter().map(String::as_str).collect();
    let target = format!("{LAKEHOUSE_CATALOG}.{}", current.table_name);
    let history = table_at(
        parent.table_name.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    let added = match appended {
        Some(Appended::Files(files)) => Some(format!("read_parquet({})", parquet_list(files)?)),
        Some(Appended::Commits { batches, rows }) => {
            let head = lakehouse_infrastructure::SnapshotPin::head(head);
            let added = appended_rows(parent.table_name.as_str(), head, batches)?;
            // Fewer when a compaction since took the rows into other files: every key then.
            (count(connection, &added)? == *rows).then_some(added)
        }
        None => None,
    };
    let (stands, added) = if let Some(added) = &added {
        (Some(target.as_str()), added)
    } else {
        ensure_room(stage.directory(), history_bytes)?;
        (None, &history)
    };
    let chosen = ChosenRows::choose(
        connection,
        &latest,
        &columns,
        (stands, added),
        stage.directory(),
        ROWS_AT_ONCE,
    )?;
    let followed = replace(connection, &target, &chosen, &columns);
    followed.with_context(|| format!("{target} did not follow {} at {head}", parent.table_name))
}

/// Replaces the rows of `target` that `chosen` took the place of with its own, in one transaction,
/// then reads them back: their count and content digest must be the rule's answer's (the shadow's
/// comparison), and the run's log line says both.
fn replace(
    connection: &Connection,
    target: &str,
    chosen: &ChosenRows,
    columns: &[&str],
) -> anyhow::Result<()> {
    let (projection, next, filter) = (columns.join(", "), chosen.next(), chosen.replaced());
    connection.execute_batch(&format!(
        "BEGIN TRANSACTION; \
         DELETE FROM {target} {filter}; \
         INSERT INTO {target} ({projection}) SELECT {projection} FROM {next}; \
         COMMIT;"
    ))?;
    let expected = digest(connection, next, columns)?;
    let found = digest(connection, &format!("{target} {filter}"), columns)?;
    tracing::info!(
        "current-table-follow table={target} rows={} digest={} found_rows={} found_digest={}",
        expected.0,
        expected.1,
        found.0,
        found.1
    );
    ensure!(
        found == expected,
        "{target} holds {} rows (digest {}) where the rule chose {} (digest {})",
        found.0,
        found.1,
        expected.0,
        expected.1
    );
    Ok(())
}

/// Refuses a first build whose history (`history_bytes`) the stage's disk cannot hold
/// [`ROOM_FACTOR`] times over. Measured where free space is (Unix, the ECS task); a history whose
/// size the snapshot does not record is not refused.
fn ensure_room(dir: &Path, history_bytes: Option<u64>) -> anyhow::Result<()> {
    let Some(bytes) = history_bytes.filter(|_| cfg!(unix)) else {
        return Ok(());
    };
    let free = foundation_publisher_core::free_space::free_bytes(dir)?;
    let needed = bytes.saturating_mul(ROOM_FACTOR);
    ensure!(
        free >= needed,
        "a first build copies the history ({bytes} bytes) to {} and needs {needed} bytes free there, \
         {free} are: give the lane's task more ephemeral storage",
        dir.display()
    );
    Ok(())
}

/// `files` as a `DuckDB` list of paths.
fn parquet_list(files: &[PathBuf]) -> anyhow::Result<String> {
    ensure!(!files.is_empty(), "a commit with no files touched no key");
    Ok(format!(
        "[{}]",
        files
            .iter()
            .map(|file| Ok(format!("'{}'", sql_path(file)?)))
            .collect::<anyhow::Result<Vec<_>>>()?
            .join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::duckdb_parquet_stage::duckdb_type;

    /// Whatever a table's columns are named: `intelligence.document_fact` holds `check`, a word SQL keeps.
    #[test]
    fn every_current_table_takes_the_rows_chosen() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let connection = Connection::open_in_memory()?;
        for parent in lakehouse_domain::industrial_complex_lakehouse_contracts() {
            let Some(latest) = parent.current_row_latest() else {
                continue;
            };
            // No test table holds a list column.
            if parent
                .columns
                .iter()
                .any(|column| duckdb_type(column.logical_type).is_none())
            {
                continue;
            }
            create_contract_table(&connection, parent, "held")?;
            create_contract_table(&connection, parent, "added")?;
            let names = sql_columns(parent);
            let columns: Vec<&str> = names.iter().map(String::as_str).collect();
            let table = parent.table_name.as_str();
            let chosen = ChosenRows::choose(
                &connection,
                &latest,
                &columns,
                (Some("held"), "added"),
                dir.path(),
                ROWS_AT_ONCE,
            )
            .context(table)?;
            count(&connection, &chosen.all(&columns, Some("held"))).context(table)?;
            replace(&connection, "held", &chosen, &columns).context(table)?;
        }
        Ok(())
    }

    #[test]
    fn a_history_the_disk_cannot_hold_twice_is_refused() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        assert!(
            ensure_room(dir.path(), None).is_ok(),
            "an unrecorded size is not refused"
        );
        if cfg!(unix) {
            let refused = ensure_room(dir.path(), Some(u64::MAX / 2));
            assert!(
                refused
                    .as_ref()
                    .is_err_and(|error| error.to_string().contains("ephemeral storage")),
                "{refused:?}"
            );
        }
        Ok(())
    }

    /// A number a place has held is in no row; of the rest the ledger's are missing from the map, and
    /// a building register's alone are in no ledger.
    #[test]
    #[allow(clippy::literal_string_with_formatting_args)] // The batch's own placeholder.
    fn a_table_follows_the_day_when_its_batch_reads_it() -> anyhow::Result<()> {
        for computed in lakehouse_domain::COMPUTED_CURRENT_TABLES {
            assert_eq!(
                computed.follows_day,
                compute_batch(computed.compute)?.contains("{today}"),
                "{}",
                computed.compute
            );
        }
        Ok(())
    }

    #[test]
    #[allow(clippy::literal_string_with_formatting_args)] // The batch's own placeholders.
    fn a_number_without_a_place_says_why() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE bridge (code VARCHAR, unit VARCHAR); CREATE TABLE ledger (pnu VARCHAR); \
             CREATE TABLE titles (pnu VARCHAR); CREATE TABLE units (pnu VARCHAR); \
             INSERT INTO bridge VALUES ('9999900000100010000', 'parcel'), ('9999900000100020000', 'admin'); \
             INSERT INTO ledger VALUES ('9999900000100010000'), ('9999900000100020000'), \
               ('9999900000100020000'), ('9999900000100030000'); \
             INSERT INTO titles VALUES ('9999900000100010000'), ('9999900000100030000'), (NULL), (''); \
             INSERT INTO units VALUES ('9999900000100040000'), ('9999900000100040000');",
        )?;
        let batch = [
            ("{gold.place_id_bridge__current}", "bridge"),
            ("{silver.land_forest_ledger__current}", "ledger"),
            ("{silver.building_register_title__current}", "titles"),
            ("{silver.building_register_unit__current}", "units"),
        ]
        .iter()
        .fold(
            compute_batch("number_without_place")?,
            |sql, (input, table)| sql.replace(input, table),
        );
        connection.execute_batch(&batch)?;
        let rows: Vec<(String, String, bool)> = connection
            .prepare("SELECT pnu, reason, has_building FROM number_without_place ORDER BY pnu")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?;
        assert_eq!(
            rows,
            [
                ("9999900000100020000", "not_on_map", false),
                ("9999900000100030000", "not_on_map", true),
                ("9999900000100040000", "not_in_ledger", true),
            ]
            .map(|(pnu, reason, building)| (
                pnu.to_owned(),
                reason.to_owned(),
                building
            ))
        );
        Ok(())
    }
}
