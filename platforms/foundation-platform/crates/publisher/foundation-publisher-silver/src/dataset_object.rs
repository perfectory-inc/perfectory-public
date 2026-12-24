//! A dataset folder whose table is read from Bronze (`split: object`): the rows one landed object gives.
//!
//! `DuckDB` reads the object itself, a JSON line at a time, and the SQL reads its lines by the name the definition gives
//! them: `line_number` and the envelope fields it names, each as JSON. The SQL returns one row per key. What a load
//! writes beside them (the object, the run and the instant) is written here once; which of the rows are appended is the
//! table contract's to say ([`crate::silver_changes`]). Whether an object is the whole of its list, so that a key it does
//! not hold has left the source, is the folder's to say (`removed_when`).

use std::path::Path;

use anyhow::{ensure, Context};
use chrono::{DateTime, Utc};
use duckdb::Connection;
use lakehouse_domain::LakehouseTableContract;

use crate::{
    dataset_stage::{
        contract, contract_literals, contract_rows, folder_file, functions_of, is_free, reads_only,
        Definition, Split,
    },
    dataset_whole::returned,
    duckdb_parquet_stage::{duckdb_type, sql_path, PYTHON_VALUES_SQL},
    kind_versions_stage::is_plain,
    silver_changes::{is_load_column, removal_column, table_key},
};

/// The version of the rows this module shapes: raise it in the change that changes a row here.
pub const CODE_VERSION: &str = "1";

/// The stage table [`ObjectDataset::read`] leaves.
pub const ROWS: &str = "object_rows";

/// What the SQL reads of a line beside its fields, and the column of the table that holds it.
const LINE_NUMBER: &str = "line_number";
const SOURCE_LINE_NUMBER: &str = "source_line_number";

/// A landed object: where it is, and what the rows read from it are stamped with.
#[derive(Clone, Copy, Debug)]
pub struct LandedObject<'a> {
    /// Its lines, gzip or plain.
    pub path: &'a Path,
    /// Its key in the lakehouse bucket.
    pub object_key: &'a str,
    /// The run that collected it.
    pub source_snapshot_id: &'a str,
    /// The load's instant.
    pub ingested_at: DateTime<Utc>,
}

/// What one object holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObjectRows {
    /// Its rows, one per key.
    pub rows: u64,
    /// Whether it is the whole list: a current key of the table it does not hold has left the source.
    pub whole: bool,
}

/// A dataset folder whose rows are read from the objects of one Bronze source.
#[derive(Debug)]
pub struct ObjectDataset {
    contract: &'static LakehouseTableContract,
    /// The Bronze source, by its ledger's slug.
    source: String,
    /// The name the SQL reads the lines under.
    lines: String,
    /// The fields of a line's envelope it reads.
    fields: Vec<String>,
    /// The `WITH` entries of the contract files the SQL may read.
    contracts: Vec<String>,
    /// The statements that make the functions the SQL calls.
    functions: Vec<String>,
    sql: &'static str,
    /// The statement that says the object is the whole list; `None`: no object of the source is.
    removed_when: Option<&'static str>,
}

impl ObjectDataset {
    /// The dataset `definition` (the text of `dataset.yaml`) with the folder's SQL `files`.
    ///
    /// # Errors
    /// Refuses what [`crate::dataset_stage::DatasetStage::of`] does of a definition's names, a key other than the
    /// table's own, any input but the lines of one Bronze source, and a field only another cut has.
    pub fn of(definition: &str, files: &[(&str, &'static str)]) -> anyhow::Result<Self> {
        let Definition {
            table,
            key,
            split,
            reads,
            contracts,
            functions,
            steps,
            sql,
            removed_when,
            renumbering_reissues,
            pins,
        } = Definition::read(definition)?;
        let contract = contract(&table)?;
        ensure!(
            split == Split::Object
                && steps.is_empty()
                && renumbering_reissues.is_empty()
                && pins.is_empty(),
            "{table} is read from Bronze objects: it names one source and its sql"
        );
        let own_key = table_key(contract)?;
        ensure!(
            key == own_key,
            "{table}: the key {key:?} is not the contract's {own_key:?}"
        );
        ensure!(
            removed_when.is_none() || removal_column(contract).is_some(),
            "{table} keeps no removal markers: its contract names no removal_column"
        );
        let mut reads = reads.into_iter();
        let (Some((lines, read)), None) = (reads.next(), reads.next()) else {
            anyhow::bail!("{table} reads the lines of one Bronze source");
        };
        is_free(&lines)?;
        let source = read
            .bronze
            .filter(|source| read.table.is_none() && read.lookup.is_none() && is_plain(source))
            .with_context(|| format!("{lines} is the lines of a Bronze source, by its slug"))?;
        ensure!(
            !read.columns.is_empty()
                && read
                    .columns
                    .iter()
                    .all(|field| is_plain(field) && field != LINE_NUMBER),
            "{lines} names the fields of a line its SQL reads beside {LINE_NUMBER}"
        );
        let file = |wanted: &str| folder_file(&table, files, wanted);
        let literals = contract_literals(contracts, |name| name == lines, &file)?;
        let sql = file(&sql)?;
        let removed_when = removed_when.map(|name| file(&name)).transpose()?;
        let given = std::iter::once(lines.as_str())
            .chain(literals.keys().map(String::as_str))
            .collect();
        for sql in std::iter::once(sql).chain(removed_when) {
            reads_only(sql, &given).with_context(|| format!("the SQL of {table}"))?;
        }
        Ok(Self {
            contract,
            source,
            functions: functions_of(
                &functions,
                &literals,
                &given,
                std::iter::once(sql).chain(removed_when),
                &file,
                PYTHON_VALUES_SQL,
            )?,
            contracts: contract_rows(&literals).into_values().collect(),
            lines,
            fields: read.columns,
            sql,
            removed_when,
        })
    }

    /// The table its rows are of.
    #[must_use]
    pub const fn contract(&self) -> &'static LakehouseTableContract {
        self.contract
    }

    /// The slug of the Bronze source whose objects it reads.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Leaves [`ROWS`]: the rows of `object` in the table's columns, one per key.
    ///
    /// # Errors
    /// A line is no JSON object, the SQL fails or returns other columns than the table's, or a row lacks its key or
    /// repeats another's.
    pub fn read(
        &self,
        connection: &Connection,
        object: &LandedObject<'_>,
    ) -> anyhow::Result<ObjectRows> {
        let LandedObject {
            path,
            object_key,
            source_snapshot_id,
            ingested_at,
        } = *object;
        ensure!(
            !object_key.contains('\'') && is_plain(source_snapshot_id),
            "{object_key:?} of the run {source_snapshot_id:?} cannot stamp a row"
        );
        connection
            .execute_batch(PYTHON_VALUES_SQL)
            .context("the readers of a JSON value")?;
        for function in &self.functions {
            connection.execute_batch(function)?;
        }
        let typed = self
            .fields
            .iter()
            .map(|field| format!("{field}: 'JSON'"))
            .collect::<Vec<_>>()
            .join(", ");
        // The file is read by the statement that shapes the rows, not into a table first: a line may hold a page of a
        // thousand items, and a table hands them on 2,048 lines at a time.
        let lines = format!(
            "{} AS (SELECT ordinality AS {LINE_NUMBER}, {} FROM read_json('{}', format = 'newline_delimited', \
             records = true, columns = {{{typed}}}) WITH ORDINALITY)",
            self.lines,
            self.fields.join(", "),
            sql_path(path)?,
        );
        let given = std::iter::once(&lines)
            .chain(&self.contracts)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE document AS WITH {given} FROM (\n{}\n);",
                self.sql
            ))
            .with_context(|| {
                format!("the SQL of {} over {object_key}", self.contract.table_name)
            })?;
        let columns = self.columns(
            &returned(connection)?,
            object_key,
            source_snapshot_id,
            ingested_at.timestamp(),
        )?;
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE {ROWS} AS SELECT {columns} FROM document; DROP TABLE document;"
            ))
            .with_context(|| format!("the columns of {}", self.contract.table_name))?;
        let whole = match self.removed_when {
            None => false,
            Some(sql) => connection
                .query_row(
                    &format!(
                        "WITH {given} SELECT coalesce(bool_and(whole), false) FROM (\n{sql}\n)"
                    ),
                    [],
                    |row| row.get(0),
                )
                .with_context(|| {
                    format!(
                        "the removed_when of {} over {object_key}",
                        self.contract.table_name
                    )
                })?,
        };
        Ok(ObjectRows {
            rows: self.checked(connection, object_key)?,
            whole,
        })
    }

    /// The table's columns over those the SQL `returned`, each of its contract's type.
    fn columns(
        &self,
        returned: &[String],
        object_key: &str,
        source_snapshot_id: &str,
        ingested_at: i64,
    ) -> anyhow::Result<String> {
        let of_sql =
            |name: &str| name == SOURCE_LINE_NUMBER || !is_load_column(self.contract, name);
        for column in returned {
            ensure!(
                of_sql(column)
                    && self
                        .contract
                        .columns
                        .iter()
                        .any(|own| own.name == column.as_str()),
                "the SQL of {} returns {column}, which is not the table's to return",
                self.contract.table_name
            );
        }
        let columns = self.contract.columns.iter().map(|column| {
            let name = column.name;
            let value = match name {
                "source_record_id" => format!("'{object_key}'"),
                "source_snapshot_id" => format!("'{source_snapshot_id}'"),
                "ingested_at_utc" => format!("to_timestamp({ingested_at})"),
                name if of_sql(name) => name.to_owned(),
                // The removal column: a row read from an object is none.
                _ => "NULL".to_owned(),
            };
            let kind = duckdb_type(column.logical_type)
                .with_context(|| format!("{name} is {}", column.logical_type))?;
            Ok(format!("CAST({value} AS {kind}) AS {name}"))
        });
        Ok(columns.collect::<anyhow::Result<Vec<_>>>()?.join(", "))
    }

    /// The count of [`ROWS`], each with a key of its own.
    fn checked(&self, connection: &Connection, object_key: &str) -> anyhow::Result<u64> {
        let key = table_key(self.contract)?;
        let missing = key
            .iter()
            .map(|column| format!("{column} IS NULL"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let (rows, keyless, keys): (i64, i64, i64) = connection.query_row(
            &format!(
                "SELECT count(*), count(*) FILTER (WHERE {missing}), count(DISTINCT ({})) FROM {ROWS}",
                key.join(", ")
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        ensure!(
            keyless == 0 && keys == rows,
            "{object_key}: of {rows} rows of {}, {keyless} lack a part of the key {key:?} and {} repeat one",
            self.contract.table_name,
            rows - keys
        );
        Ok(u64::try_from(rows)?)
    }
}

#[cfg(test)]
mod tests;
