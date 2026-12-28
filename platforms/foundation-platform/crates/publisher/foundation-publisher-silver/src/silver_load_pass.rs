//! One table's rows in a pass of a Bronze-object Silver load.
//!
//! A pass loads the objects one plan fetched and commits once per table. Its objects are still
//! compared one after another, oldest first, each with what a commit per object would have shown
//! it: the table's rows at the head the pass started on, read once, and the rows the objects before
//! it in the pass added. A removal followed by a re-add in one pass is then seen as it was by the
//! commit per object. The pass's rows become the commit's files, named after its objects: one set
//! per value of an identity-partitioned table's partition columns, as the commit takes them.
//!
//! A large table each object reads only a part of (a data.go.kr file's periods) has its head read
//! through instead ([`PassRows::open_read`]): the head is the same snapshot for the whole pass, so
//! each compare reads only what it filters, as the load did before the pass.

use anyhow::Context;
use foundation_publisher_core::lakehouse_data_commit::{
    CurrentTableUnbuilt, StagedFile, TableShape,
};
use lakehouse_domain::{LakehouseTableContract, TableName};
use lakehouse_infrastructure::{
    iceberg_rest_catalog::CurrentRowsAt, IcebergRestCatalog, SnapshotPin,
};

use crate::chosen_rows::{ChosenRows, ROWS_AT_ONCE};
use crate::duckdb_parquet_stage::{
    appended_rows, create_contract_table, table_at, with_contract_columns, DuckDbParquetStage,
    STAGED_FILE_BYTES,
};

/// The snapshot `main` of `table` is at now; `None` for a table with none.
///
/// # Errors
/// A table that is missing or outside the run's list, or a catalog that cannot be asked.
pub async fn head(catalog: &IcebergRestCatalog, table: TableName) -> anyhow::Result<Option<i64>> {
    Ok(catalog
        .load_main_snapshot_history(table)
        .await?
        .with_context(|| format!("{table} does not exist"))?
        .first()
        .map(|snapshot| snapshot.snapshot_id))
}

/// The snapshot an input `table` is read and pinned at.
///
/// The newest that changed its rows (`lakehouse_infrastructure::data_head`), so a compaction moves
/// no pin; `None` for a table with none. A table's own head, which a commit follows, is [`head`].
///
/// # Errors
/// A table that is missing or outside the run's list, or a catalog that cannot be asked.
pub async fn input_pin(
    catalog: &IcebergRestCatalog,
    table: TableName,
) -> anyhow::Result<Option<i64>> {
    catalog
        .load_input_pin(table)
        .await?
        .with_context(|| format!("{table} does not exist"))
}

/// [`input_pin`], refusing a table that holds no row to place others by.
///
/// # Errors
/// As [`input_pin`], and a table that holds no row.
pub async fn pinned(catalog: &IcebergRestCatalog, table: TableName) -> anyhow::Result<i64> {
    input_pin(catalog, table)
        .await?
        .with_context(|| format!("{table} holds no rows to place rows by"))
}

/// `contract`'s rows at its snapshot `head` as a writer compares with them.
///
/// A pass or a release compare reads its current table's where it keeps one, never the rule over
/// its history; the table's own otherwise. At a candidate this run wrote, the rows it added are in
/// them. They are found here and opened on the stage that reads them ([`HeadRowsAt::open`]).
///
/// The writer brings the current table to the head first (`LakehouseDataCommitter::follow_current_of`),
/// which builds one never built when its history is small, so from its first run on it reads only the
/// current table.
///
/// # Errors
/// `CurrentTableUnbuilt` when the current table stands at no snapshot of `head`'s rows (a history
/// over the first-fill ceiling, held for the owner's approved run); the catalog cannot be read.
pub async fn rows_at_head(
    catalog: &IcebergRestCatalog,
    contract: &'static LakehouseTableContract,
    head: i64,
) -> anyhow::Result<HeadRowsAt> {
    let table = contract.table_name;
    let at = match contract.current_table() {
        None => None,
        Some(current) => Some(catalog.load_current_rows(contract, head).await?.ok_or_else(|| {
            CurrentTableUnbuilt(format!(
                "{} stands at no snapshot of {table}'s head {head}, and its history is not read in its place",
                current.table_name
            ))
        })?),
    };
    Ok(HeadRowsAt { contract, head, at })
}

/// Where `contract`'s rows stand at its snapshot `head`: `at`, or in the table itself when it keeps
/// no current table.
pub struct HeadRowsAt {
    /// The table.
    pub contract: &'static LakehouseTableContract,
    /// Its snapshot.
    pub head: i64,
    /// Where its current rows stand.
    pub at: Option<CurrentRowsAt>,
}

/// A table's rows at a snapshot: a relation of the stage that opened them, for as long as this lives.
pub struct HeadRows {
    relation: String,
    _chosen: Option<ChosenRows>,
}

impl HeadRows {
    /// The relation.
    #[must_use]
    pub fn relation(&self) -> &str {
        &self.relation
    }
}

impl HeadRowsAt {
    /// Opens the rows on `stage`: the pinned relation itself, or, at a candidate, what following it
    /// will make of the current table, chosen once on the stage's disk.
    ///
    /// # Errors
    /// The table is outside the run's list, or `DuckDB` cannot read or choose its rows.
    pub fn open(&self, stage: &DuckDbParquetStage) -> anyhow::Result<HeadRows> {
        let (table, head) = (
            self.contract.table_name.as_str(),
            SnapshotPin::head(self.head),
        );
        let (Some(at), Some(kept), Some(latest)) = (
            &self.at,
            self.contract.current_table(),
            self.contract.current_row_latest(),
        ) else {
            return Ok(HeadRows {
                relation: table_at(table, head)?,
                _chosen: None,
            });
        };
        let published = at
            .current
            .map(|current| table_at(kept.table_name.as_str(), SnapshotPin::head(current)))
            .transpose()?;
        let added = match &published {
            Some(published) if at.batches.is_empty() => {
                return Ok(HeadRows {
                    relation: published.clone(),
                    _chosen: None,
                })
            }
            Some(_) => appended_rows(table, head, &at.batches)?,
            None => table_at(table, head)?,
        };
        let columns: Vec<&str> = self
            .contract
            .columns
            .iter()
            .map(|column| column.name)
            .collect();
        let chosen = ChosenRows::choose(
            stage.connection(),
            &latest,
            &columns,
            (published.as_deref(), &added),
            stage.directory(),
            ROWS_AT_ONCE,
        )?;
        Ok(HeadRows {
            relation: chosen.all(&columns, published.as_deref()),
            _chosen: Some(chosen),
        })
    }
}

/// The stage tables of one table's pass: its head's rows, the rows the pass adds, and the relation
/// of both an object is compared with.
pub struct PassRows {
    contract: &'static LakehouseTableContract,
    rows: String,
    current: String,
}

/// The `DuckDB` expression whose value is a row's partition under `field` of the contract: a column (identity), or
/// `truncate(W, column)` of a text column, its first W characters, which the committer reads back from the file's
/// bounds (`lakehouse_data_commit`). A pass writes one file per partition, so each must be one of these: the 실거래
/// table is `truncate(4, deal_ym)` (W121g, 2026-12-04: its first pass of one commit refused it).
///
/// # Errors
/// The field is another transform, or names no text column.
fn partition_expression(contract: &LakehouseTableContract, field: &str) -> anyhow::Result<String> {
    let column = |name: &str| contract.columns.iter().find(|column| column.name == name);
    if column(field).is_some() {
        return Ok(field.to_owned());
    }
    let truncated = field
        .strip_prefix("truncate(")
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|args| args.split_once(','))
        .and_then(|(width, name)| Some((width.trim().parse::<u32>().ok()?, name.trim())));
    match truncated {
        Some((width, name))
            if width > 0 && column(name).is_some_and(|column| column.logical_type == "string") =>
        {
            Ok(format!("left({name}, {width})"))
        }
        _ => anyhow::bail!(
            "{} is partitioned by {field}: a pass writes identity and text truncate partitions",
            contract.table_name
        ),
    }
}

impl PassRows {
    /// Opens the pass of `contract`'s table in `stage`. `head` is the table at the snapshot the pass
    /// commits on (a pinned relation, `duckdb_parquet_stage::table_at`), read once here; `None` for a
    /// table with no snapshot, or one whose rows the load does not compare.
    ///
    /// # Errors
    /// A table partitioned by a transform (`bucket`, `truncate`: the pass computes no transform), a
    /// column type `DuckDB` has no reader for, or a `DuckDB` failure.
    pub fn open(
        stage: &DuckDbParquetStage,
        contract: &'static LakehouseTableContract,
        head: Option<&str>,
    ) -> anyhow::Result<Self> {
        Self::opened(stage, contract, head.map(|head| (head, true)))
    }

    /// [`Self::open`] with the head read through rather than copied: `head` stays the pinned
    /// relation, and each compare reads from it what its filter keeps.
    ///
    /// # Errors
    /// As [`Self::open`].
    pub fn open_read(
        stage: &DuckDbParquetStage,
        contract: &'static LakehouseTableContract,
        head: &str,
    ) -> anyhow::Result<Self> {
        Self::opened(stage, contract, Some((head, false)))
    }

    /// `head` and whether it is copied into the stage.
    fn opened(
        stage: &DuckDbParquetStage,
        contract: &'static LakehouseTableContract,
        head: Option<(&str, bool)>,
    ) -> anyhow::Result<Self> {
        for field in contract.partition_spec {
            partition_expression(contract, field)?;
        }
        let name = contract.table_name.replace('.', "_");
        let (head_rows, rows, current) = (
            format!("pass_head_{name}"),
            format!("pass_rows_{name}"),
            format!("pass_current_{name}"),
        );
        let connection = stage.connection();
        create_contract_table(connection, contract, &rows)?;
        let pass = Self {
            contract,
            rows,
            current,
        };
        match head {
            Some((head, copied)) => {
                let source = with_contract_columns(connection, contract, head)?;
                let select = format!("SELECT {} FROM {source}", pass.columns());
                if copied {
                    create_contract_table(connection, contract, &head_rows)?;
                    connection
                        .execute_batch(&format!("INSERT INTO {head_rows} BY NAME {select}"))?;
                } else {
                    connection.execute_batch(&format!(
                        "CREATE OR REPLACE VIEW {head_rows} AS {select}"
                    ))?;
                }
            }
            None => create_contract_table(connection, contract, &head_rows)?,
        }
        connection.execute_batch(&format!(
            "CREATE OR REPLACE VIEW {} AS SELECT * FROM {head_rows} UNION ALL SELECT * FROM {}",
            pass.current, pass.rows
        ))?;
        Ok(pass)
    }

    /// The relation an object's rows are compared with: the head's rows and the rows the objects
    /// before it in the pass added, in the table's columns.
    #[must_use]
    pub fn current(&self) -> &str {
        &self.current
    }

    /// The rows the pass added so far: a relation of this stage.
    #[must_use]
    pub fn rows(&self) -> &str {
        &self.rows
    }

    /// Adds the rows of `relation`, which holds the table's columns by name (and may hold more), and
    /// returns how many.
    ///
    /// # Errors
    /// `relation` lacks a column of the table, or a `DuckDB` failure.
    pub fn add(&self, stage: &DuckDbParquetStage, relation: &str) -> anyhow::Result<u64> {
        let added = stage.connection().execute(
            &format!(
                "INSERT INTO {} BY NAME SELECT {} FROM {relation}",
                self.rows,
                self.columns()
            ),
            [],
        )?;
        Ok(u64::try_from(added)?)
    }

    /// Folds the pass's rows that would stand as two current rows of one key: rows of a key tied on
    /// every `newest_first` column (one commit stamps one load instant on every object of the pass),
    /// or, in a table that keeps ties, rows equal in every column. The row added last stays: a later
    /// object of the pass is the newer answer. Returns the stage table of the rows taken out, for
    /// the row account; `None` for a table that keeps no newest row per key.
    ///
    /// # Errors
    /// A `DuckDB` failure.
    pub fn fold(&self, stage: &DuckDbParquetStage) -> anyhow::Result<Option<String>> {
        let Some(latest) = self.contract.current_row_latest() else {
            return Ok(None);
        };
        let tied = if latest.keep_ties {
            self.columns()
        } else {
            latest
                .key
                .iter()
                .chain(latest.newest_first)
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        };
        let (rows, folded) = (&self.rows, format!("{}_folded", self.rows));
        // `rowid` grows with each INSERT, so it orders the objects; inside one object's rows it is
        // arbitrary, and a lane's object already holds one row per key.
        stage.connection().execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {rows}_beaten AS SELECT rowid AS pass_rowid FROM {rows} \
             QUALIFY row_number() OVER (PARTITION BY {tied} ORDER BY rowid DESC) > 1;\n\
             CREATE OR REPLACE TEMP TABLE {folded} AS SELECT * FROM {rows} \
             WHERE rowid IN (SELECT pass_rowid FROM {rows}_beaten);\n\
             DELETE FROM {rows} WHERE rowid IN (SELECT pass_rowid FROM {rows}_beaten);"
        ))?;
        Ok(Some(folded))
    }

    /// The pass's rows in the table's sort order as files for its one commit, each about
    /// [`STAGED_FILE_BYTES`] and named `name-0000`, …, or `name-p0001-0000`, … per partition value
    /// of a partitioned table; none when the pass added no row.
    ///
    /// # Errors
    /// What `DuckDbParquetStage::write_split` refuses, or a `DuckDB` failure.
    pub fn write(
        &self,
        stage: &DuckDbParquetStage,
        shape: &TableShape,
        name: &str,
    ) -> anyhow::Result<Vec<StagedFile>> {
        let order = if self.contract.sort_order.is_empty() {
            String::new()
        } else {
            format!(" ORDER BY {}", self.contract.sort_order.join(", "))
        };
        let partition = self.contract.partition_spec;
        if partition.is_empty() {
            return stage.write_split(
                shape,
                &format!("SELECT * FROM {}{order}", self.rows),
                name,
                STAGED_FILE_BYTES,
            );
        }
        let parts = format!("{}_parts", self.rows);
        let connection = stage.connection();
        let expressions = partition
            .iter()
            .map(|field| partition_expression(self.contract, field))
            .collect::<anyhow::Result<Vec<_>>>()?;
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {parts} AS SELECT *, \
             dense_rank() OVER (ORDER BY {}) AS pass_part FROM {}",
            expressions.join(", "),
            self.rows
        ))?;
        let count: i64 = connection.query_row(
            &format!("SELECT coalesce(max(pass_part), 0) FROM {parts}"),
            [],
            |row| row.get(0),
        )?;
        // One copy per partition value, not one partitioned copy: a partitioned `COPY` keeps no
        // order inside its files (measured on `DuckDB` v2.0.0, W143 2026-12-16: 3,000,000 rows
        // `ORDER BY` two columns into four partitions, 12 of the 15 files out of order inside a row
        // group), and these files keep the table's sort order.
        let mut files = Vec::new();
        for part in 1..=count {
            files.extend(stage.write_split(
                shape,
                &format!("SELECT * FROM {parts} WHERE pass_part = {part}{order}"),
                &format!("{name}-p{part:04}"),
                STAGED_FILE_BYTES,
            )?);
        }
        Ok(files)
    }

    fn columns(&self) -> String {
        self.contract
            .columns
            .iter()
            .map(|column| column.name)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests;
