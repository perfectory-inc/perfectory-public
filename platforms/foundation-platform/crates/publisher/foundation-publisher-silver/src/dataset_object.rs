//! A dataset folder whose table is read from Bronze (`split: object`): the rows one landed object gives.
//!
//! `DuckDB` reads the object itself, a JSON line at a time, and the SQL reads its lines by the name the definition gives
//! them: `line_number` and the envelope fields it names, each as JSON. The SQL returns what each line tells, the lines
//! apart. What a load writes beside them (the object, the run and the instant) is written here once; which of the rows are
//! appended is the table contract's to say ([`crate::silver_changes`]). Whether an object is the whole of its list, so that
//! a key it does not hold has left the source, is the folder's to say (`removed_when`).
//!
//! What an object tells twice stands as it was told last (`ObjectDataset::told_last`), for a list moves on between two of
//! its pages and a question may be asked again: a table of whole lists keeps the list of the last line that tells one, and
//! any other the last row of each key, in the order the SQL returns them. An SQL that joins says that order itself
//! (`ORDER BY`) where one line can tell a key twice.
//!
//! A function that reads a number, a day or a time gives its `value` beside the `text` it read it from: the table keeps
//! the value, and the texts that gave none are counted here once ([`ObjectRows::cells`]). A column the SQL tells rows
//! apart by is the `.value` alone, for a row without it is no row.
//!
//! A row's parcel is not the SQL's to find: a second statement (`parcel`) tells the code and the addresses of each row
//! from the table's own columns, so a row the table holds is asked about as one just read is, and the rows go through the
//! one place-identity resolver. The resolver holds the parcels asked about alone, so a load asks for all of its objects
//! first ([`ObjectDataset::ask`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use anyhow::{ensure, Context};
use chrono::{DateTime, Utc};
use dataset_folder::{Definition, Split};
use duckdb::Connection;
use foundation_publisher_core::lakehouse_data_commit::Cells;
use lakehouse_domain::{LakehouseRowVersions, LakehouseTableContract};
use serde::Serialize;

use crate::{
    dataset_stage::{
        contract, contract_literals, contract_rows, folder_file, functions_of, is_free, reads_only,
    },
    dataset_whole::returned,
    duckdb_parquet_stage::{duckdb_type, sql_path, DuckDbParquetStage, PYTHON_VALUES_SQL},
    kind_versions_stage::is_plain,
    place_identity_stage,
    row_account_count::read_cells,
    silver_changes::{
        changed_editions_of, changed_of, is_load_column, list_changes_of, removal_column, removed,
        same, table_key, COMPARED_AT,
    },
};

mod follow;

pub use follow::Followed;

/// The version of the rows this module shapes: raise it in the change that changes a row here.
pub const CODE_VERSION: &str = "1";

/// The stage table [`ObjectDataset::read`] leaves.
pub const ROWS: &str = "object_rows";

/// The stage table [`ObjectDataset::changes`] leaves.
pub const CHANGES: &str = "object_changes";

/// What the SQL reads of a line beside its fields, and the column of the table that holds it.
const LINE_NUMBER: &str = "line_number";
const SOURCE_LINE_NUMBER: &str = "source_line_number";

/// The columns the resolver fills, of every table whose folder names a `parcel`.
const PARCEL_COLUMNS: [&str; 3] = ["pnu", "pnu_basis", "pnu_unresolved_reason"];
/// Those it fills of a table that has them: how many parcels a row's code or address names, the 법정동 it
/// names, and the register's lot the parcel edition no longer holds.
const MORE_PARCEL_COLUMNS: [&str; 3] = ["pnu_candidate_count", "legal_dong_code", "register_pnu"];

/// The name the `parcel` statement reads the rows by: the table's columns, those the resolver fills NULL.
const PARCEL_ROWS: &str = "rows";
/// What it returns beside the key: the addresses, the first asked first, the 지번 address before the road address.
const ADDRESSES: &str = "addresses";
/// And the PNU the source gives, which goes first. The SQL of a source that gives none returns no such column.
const CODE: &str = "code";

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
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObjectRows {
    /// Its lines.
    pub lines: u64,
    /// Of them, those a row was read from: of an object that holds nothing but error pages, none.
    pub lines_with_rows: u64,
    /// Its rows, one per key.
    pub rows: u64,
    /// Whether it is the whole list: a current key of the table it does not hold has left the source.
    pub whole: bool,
    /// Of each column of its rows read from a text, the cells written and those that gave no value.
    pub cells: BTreeMap<String, Cells>,
}

/// What of an object its table does not hold yet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObjectChanges {
    /// The rows of [`CHANGES`], the markers among them: of the keys missed once too.
    pub rows: u64,
    /// Of them, the markers of the keys that left the source.
    pub removed: u64,
}

/// How many of the rows appended to a table on parcels changed theirs in one way.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ParcelChange {
    /// `found`, `moved` or `lost`; `same` of a row that changed otherwise; `new` of a key the table did not hold.
    pub parcel: String,
    /// How its parcel was found before, or why it was not.
    pub from: Option<String>,
    /// How it is found now, or why it is not.
    pub to: Option<String>,
    /// Whether the edition still holds the parcel it stood on, as far as the pass asked for it: a row that lost such a one
    /// lost it to no change of the land.
    pub held: bool,
    /// The rows.
    pub rows: u64,
}

/// A dataset folder whose rows are read from the objects of one Bronze source.
#[derive(Debug)]
pub struct ObjectDataset {
    contract: &'static LakehouseTableContract,
    /// What tells one row of an object from another.
    key: Vec<String>,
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
    /// What a row says when its source is done with it ([`list_changes_of`]).
    closed_at_once_when: Option<String>,
    /// The statement that tells what each row's parcel is found by; `None`: the table's rows are placed on none.
    parcel: Option<&'static str>,
}

/// Refuses a key that is not the table's own, or of a table that appends whole lists one that tells no row of a list from
/// another.
fn tells_rows_apart(
    contract: &LakehouseTableContract,
    table: &str,
    key: &[String],
) -> anyhow::Result<()> {
    if let Some(per) = lists_per(contract) {
        ensure!(
            !per.is_empty()
                && per.iter().all(|column| key.iter().any(|own| own == column))
                && key
                    .iter()
                    .all(|name| !is_load_column(contract, name) && has(contract, name)),
            "{table}: the key {key:?} tells no row of a list of {per:?} from another"
        );
    } else {
        let own_key = table_key(contract)?;
        ensure!(
            key == own_key,
            "{table}: the key {key:?} is not the contract's {own_key:?}"
        );
    }
    Ok(())
}

impl ObjectDataset {
    /// The dataset `definition` (the text of `dataset.yaml`) with the folder's SQL `files`.
    ///
    /// # Errors
    /// Refuses what [`crate::dataset_stage::DatasetStage::of`] does of a definition's names, a key other than the
    /// table's own (of a table that appends whole lists: one without the columns a list is of), any input but the lines
    /// of one Bronze source, and a field only another cut has.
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
            closed_at_once_when,
            parcel,
            documents_of,
            ..
        } = Definition::read(definition)?;
        let contract = contract(&table)?;
        ensure!(
            split == Some(Split::Object) && steps.is_empty() && documents_of.is_empty(),
            "{table} is read from Bronze objects: it names one source and its sql"
        );
        tells_rows_apart(contract, &table, &key)?;
        ensure!(
            removed_when.is_none() || removal_column(contract).is_some(),
            "{table} keeps no removal markers: its contract names no removal_column"
        );
        ensure!(
            parcel.is_none() || PARCEL_COLUMNS.iter().all(|name| has(contract, name)),
            "{table} is placed on no parcel: its contract lacks one of {PARCEL_COLUMNS:?}"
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
        let parcel = parcel.map(|name| file(&name)).transpose()?;
        let given = std::iter::once(lines.as_str())
            .chain(literals.keys().map(String::as_str))
            .collect();
        for sql in std::iter::once(sql).chain(removed_when) {
            reads_only(sql, &given).with_context(|| format!("the SQL of {table}"))?;
        }
        if let Some(sql) = parcel {
            reads_only(sql, &BTreeSet::from([PARCEL_ROWS]))
                .with_context(|| format!("the parcel SQL of {table}"))?;
        }
        if let Some(over) = &closed_at_once_when {
            reads_only(
                &format!("SELECT {over} FROM {PARCEL_ROWS}, (SELECT now() AS {COMPARED_AT})"),
                &BTreeSet::from([PARCEL_ROWS]),
            )
            .with_context(|| format!("closed_at_once_when of {table}"))?;
        }
        Ok(Self {
            contract,
            key,
            source,
            functions: functions_of(
                &functions,
                &literals,
                &given,
                std::iter::once(sql).chain(removed_when).chain(parcel),
                &file,
                &readers(),
            )?,
            contracts: contract_rows(&literals).into_values().collect(),
            lines,
            fields: read.columns,
            sql,
            removed_when,
            closed_at_once_when,
            parcel,
        })
    }

    /// The table its rows are of.
    #[must_use]
    pub const fn contract(&self) -> &'static LakehouseTableContract {
        self.contract
    }

    /// Whether an object of the source can be its whole list, so the table holds that list as of the day it was
    /// collected.
    #[must_use]
    const fn follows_a_list(&self) -> bool {
        self.removed_when.is_some()
    }

    /// Whether its rows are put on parcels, which a load reads first ([`Self::ask`]).
    #[must_use]
    pub const fn names_a_parcel(&self) -> bool {
        self.parcel.is_some()
    }

    /// The slug of the Bronze source whose objects it reads.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Leaves [`ROWS`]: the rows of `object` in the table's columns, one per key.
    ///
    /// Of a folder that names a `parcel` the resolver's reference tables and the served parcels its rows ask about are on
    /// the stage ([`place_identity_stage::load_reference`], [`Self::ask`], [`place_identity_stage::read_served`]): a
    /// parcel nobody asked about reads as absent.
    ///
    /// # Errors
    /// A line is no JSON object, the SQL fails or returns other columns than the table's, or a row lacks its key or
    /// repeats another's of its list.
    pub fn read(
        &self,
        stage: &DuckDbParquetStage,
        object: &LandedObject<'_>,
    ) -> anyhow::Result<ObjectRows> {
        let connection = stage.connection();
        let object_key = object.object_key;
        let (given, cells) = self.shaped(stage, object)?;
        let (rows, lines_with_rows) = self.checked(connection, object_key)?;
        self.placed(stage).with_context(|| {
            format!(
                "the parcels of {} over {object_key}",
                self.contract.table_name
            )
        })?;
        let whole = self.removed_when.map_or_else(
            || "false".to_owned(),
            |sql| format!("(SELECT coalesce(bool_and(whole), false) FROM (\n{sql}\n))"),
        );
        let (lines, whole): (i64, bool) = connection
            .query_row(
                &format!(
                    "WITH {given} SELECT (SELECT count(*) FROM {}), {whole}",
                    self.lines
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .with_context(|| {
                format!(
                    "the lines and the removed_when of {} over {object_key}",
                    self.contract.table_name
                )
            })?;
        Ok(ObjectRows {
            lines: u64::try_from(lines)?,
            lines_with_rows,
            rows,
            whole,
            cells,
        })
    }

    /// Leaves [`ROWS`], the rows of `object` in the table's columns but for their parcels, and returns the `WITH` entries
    /// the folder's SQL reads its lines by, and the cells of the rows read from a text.
    fn shaped(
        &self,
        stage: &DuckDbParquetStage,
        object: &LandedObject<'_>,
    ) -> anyhow::Result<(String, BTreeMap<String, Cells>)> {
        let LandedObject {
            object_key,
            source_snapshot_id,
            ingested_at,
            ..
        } = *object;
        ensure!(
            !object_key.contains('\'') && is_plain(source_snapshot_id),
            "{object_key:?} of the run {source_snapshot_id:?} cannot stamp a row"
        );
        let connection = stage.connection();
        self.functions_made(connection)?;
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
            sql_path(object.path)?,
        );
        let given = std::iter::once(&lines)
            .chain(&self.contracts)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE document AS WITH {given} SELECT * EXCLUDE (_at) \
                 FROM (SELECT *, row_number() OVER () AS _at FROM (\n{}\n)) QUALIFY {};",
                self.sql,
                self.told_last(),
            ))
            .with_context(|| {
                format!(
                    "the SQL of {} over {}",
                    self.contract.table_name, object.object_key
                )
            })?;
        self.owns(&returned(connection)?)?;
        let cells = read_cells(connection, "document")?;
        let columns = self.columns(object_key, source_snapshot_id, ingested_at.timestamp())?;
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE {ROWS} AS SELECT {columns} FROM document; DROP TABLE document;"
            ))
            .with_context(|| format!("the columns of {}", self.contract.table_name))?;
        Ok((given, cells))
    }

    /// Whether a row of the SQL, the `_at`th it returned, is not told again after it.
    fn told_last(&self) -> String {
        lists_per(self.contract).map_or_else(
            || {
                format!(
                    "row_number() OVER (PARTITION BY {} ORDER BY {SOURCE_LINE_NUMBER} DESC, _at DESC) = 1",
                    self.key.join(", ")
                )
            },
            |per| {
                format!(
                    "{SOURCE_LINE_NUMBER} = max({SOURCE_LINE_NUMBER}) OVER (PARTITION BY {})",
                    per.join(", ")
                )
            },
        )
    }

    /// Puts what the rows of `objects` tell of their parcels where the resolver reads what it is asked about, all of a
    /// load's at once: [`place_identity_stage::read_served`] then holds every parcel [`Self::read`] looks for.
    ///
    /// The resolver's reference tables are on the stage ([`place_identity_stage::load_reference`]).
    ///
    /// # Errors
    /// The SQL of a folder fails over its object, or the addresses cannot be read.
    pub fn ask(
        stage: &DuckDbParquetStage,
        objects: &[(&Self, LandedObject<'_>)],
    ) -> anyhow::Result<()> {
        Self::ask_of(stage, || {
            for (folder, object) in objects {
                if folder.names_a_parcel() {
                    folder.shaped(stage, object)?;
                    folder.checked(stage.connection(), object.object_key)?;
                    folder.tell(stage.connection())?;
                }
            }
            Ok(())
        })
    }

    /// Puts what `tell` adds to `object_tells` where the resolver reads what it is asked about.
    fn ask_of(
        stage: &DuckDbParquetStage,
        tell: impl FnOnce() -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let connection = stage.connection();
        connection.execute_batch(
            "CREATE OR REPLACE TEMP TABLE object_tells (pnu VARCHAR, address VARCHAR);",
        )?;
        tell()?;
        connection.execute_batch(
            "CREATE OR REPLACE TEMP TABLE place_rows AS SELECT row_number() OVER () AS _row, pnu, address FROM object_tells; \
             DROP TABLE object_tells;",
        )?;
        place_identity_stage::offers(stage)
    }

    /// Adds what [`ROWS`] tell of their parcels to `object_tells`.
    fn tell(&self, connection: &Connection) -> anyhow::Result<()> {
        let code = if self.told(connection)? { CODE } else { "NULL" };
        connection.execute_batch(&format!(
            "INSERT INTO object_tells \
             SELECT DISTINCT CAST({code} AS VARCHAR), coalesce(unnest({ADDRESSES}), '') FROM document; \
             DROP TABLE document;"
        ))?;
        Ok(())
    }

    /// Makes the functions the folder's SQL may call.
    fn functions_made(&self, connection: &Connection) -> anyhow::Result<()> {
        connection
            .execute_batch(&readers())
            .context("the readers of a JSON value and of an address")?;
        for function in &self.functions {
            connection.execute_batch(function)?;
        }
        Ok(())
    }

    /// Leaves [`CHANGES`]: of [`ROWS`], as [`Self::read`] left them of `object`, what the table does not hold.
    ///
    /// Compared with `current`, the table's rows as the load shows them to this object
    /// (`crate::silver_load_pass::PassRows::current`): the rows whose key is new or whose content changed, and of a whole
    /// list a marker for each current key it does not hold, which the second in a row closes ([`list_changes_of`]); of a table that appends whole lists, every row of a list that
    /// is new or changed ([`changed_editions_of`]). `rederived`: the object is read again under a new code
    /// version, so a row or a list the table holds a newer answer of is not one.
    ///
    /// # Errors
    /// The table keeps neither a newest row per key nor the newest list, or a `DuckDB` failure.
    pub fn changes(
        &self,
        stage: &DuckDbParquetStage,
        object: &LandedObject<'_>,
        read: &ObjectRows,
        current: &str,
        rederived: bool,
    ) -> anyhow::Result<ObjectChanges> {
        if self.follows_a_list() {
            let (rows, removed) = list_changes_of(
                stage,
                self.contract,
                current,
                (ROWS, CHANGES),
                (read.whole, self.closed_at_once_when.as_deref()),
                (
                    object.object_key,
                    object.source_snapshot_id,
                    object.ingested_at.timestamp(),
                ),
            )?;
            return Ok(ObjectChanges { rows, removed });
        }
        if lists_per(self.contract).is_some() {
            let rows = changed_editions_of(
                stage,
                self.contract,
                Some(current),
                (ROWS, CHANGES),
                rederived,
            )?;
            return Ok(ObjectChanges { rows, removed: 0 });
        }
        let mut compared = table_key(self.contract)?;
        compared.extend(self.contract.content_columns());
        let rows = changed_of(
            stage,
            self.contract,
            Some(current),
            (ROWS, CHANGES),
            &compared,
            rederived,
        )?;
        Ok(ObjectChanges { rows, removed: 0 })
    }

    /// How the parcels of [`CHANGES`] differ from those of the rows they were compared with, the markers aside; of a table on
    /// no parcel, nothing.
    ///
    /// # Errors
    /// The table keeps no newest row per key, or a `DuckDB` failure.
    pub fn parcel_changes(&self, stage: &DuckDbParquetStage) -> anyhow::Result<Vec<ParcelChange>> {
        if !self.names_a_parcel() {
            return Ok(Vec::new());
        }
        let key = table_key(self.contract)?;
        let first = key.first().context("a key of no column")?;
        stage
            .connection()
            .prepare(&format!(
                "SELECT CASE WHEN c.{first} IS NULL THEN 'new' WHEN c.pnu IS NOT DISTINCT FROM s.pnu THEN 'same' \
                             WHEN s.pnu IS NULL THEN 'lost' WHEN c.pnu IS NULL THEN 'found' ELSE 'moved' END AS parcel, \
                        coalesce(c.pnu_basis, c.pnu_unresolved_reason) AS before, \
                        coalesce(s.pnu_basis, s.pnu_unresolved_reason) AS after, \
                        EXISTS (SELECT 1 FROM place_served_read p WHERE p.pnu = c.pnu) AS held, count(*) \
                 FROM (FROM {CHANGES} WHERE ({}) IS NOT TRUE) s LEFT JOIN {CHANGES}_current c ON {} \
                 GROUP BY ALL ORDER BY ALL",
                removed(self.contract),
                same(&key),
            ))?
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })?
            .map(|found| {
                let (parcel, from, to, held, rows): (String, _, _, _, i64) = found?;
                Ok(ParcelChange { parcel, from, to, held, rows: u64::try_from(rows)? })
            })
            .collect()
    }

    /// Leaves `document`: of each of [`ROWS`], its key, its `addresses` and the `code` of a source that gives one; whether
    /// it does.
    fn told(&self, connection: &Connection) -> anyhow::Result<bool> {
        let sql = self.parcel.context("the rows are placed on no parcel")?;
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE document AS WITH {PARCEL_ROWS} AS (FROM {ROWS}) \
             SELECT * REPLACE (CASE WHEN len({ADDRESSES}) > 0 THEN CAST({ADDRESSES} AS VARCHAR[]) ELSE [''] END AS {ADDRESSES}) \
             FROM (\n{sql}\n);"
        ))?;
        let returned = returned(connection)?.into_iter().collect::<BTreeSet<_>>();
        let coded = returned.contains(CODE);
        let mut wanted = self.key.iter().cloned().collect::<BTreeSet<_>>();
        wanted.insert(ADDRESSES.to_owned());
        wanted.extend(coded.then(|| CODE.to_owned()));
        ensure!(
            returned == wanted,
            "the parcel SQL returns {returned:?}: it tells of each key its {ADDRESSES}, and its {CODE} if the source gives one"
        );
        let key = self.key.join(", ");
        let (rows, told, keys, held): (i64, i64, i64, i64) = connection.query_row(
            &format!(
                "SELECT (SELECT count(*) FROM {ROWS}), (SELECT count(*) FROM document), \
                        (SELECT count(DISTINCT ({key})) FROM document), \
                        (SELECT count(*) FROM {ROWS} SEMI JOIN document USING ({key}))"
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        ensure!(
            told == rows && keys == rows && held == rows,
            "the parcel SQL tells {told} times of {keys} keys, {held} of them those of the {rows} rows"
        );
        Ok(coded)
    }

    /// Puts [`ROWS`], each with a key of its own, on their parcels.
    fn placed(&self, stage: &DuckDbParquetStage) -> anyhow::Result<()> {
        if !self.names_a_parcel() {
            return Ok(());
        }
        let connection = stage.connection();
        let coded = self.told(connection)?;
        let width: i64 = connection.query_row(
            &format!("SELECT coalesce(max(len({ADDRESSES})), 1) FROM document"),
            [],
            |row| row.get(0),
        )?;
        connection.execute_batch(
            "CREATE OR REPLACE TEMP TABLE object_unplaced AS SELECT row_number() OVER () AS _row, * FROM document; \
             DROP TABLE document;",
        )?;
        place_identity_stage::offer_addresses(
            stage,
            "object_unplaced",
            coded.then_some(CODE),
            &(1..=width)
                .map(|at| format!("{ADDRESSES}[{at}]"))
                .collect::<Vec<_>>(),
        )?;
        place_identity_stage::place_offered(stage)?;
        // Of a source that gives no code the address alone says why a row has no parcel.
        let (found, reason) = if coded {
            ("place_result", "pnu_unresolved_reason")
        } else {
            ("place_address_result", "reason")
        };
        let filled = PARCEL_COLUMNS
            .iter()
            .chain(&MORE_PARCEL_COLUMNS)
            .filter(|name| has(self.contract, name))
            .map(|name| format!("{name} = p.{name}"))
            .collect::<Vec<_>>()
            .join(", ");
        let same = self
            .key
            .iter()
            .map(|name| format!("{ROWS}.{name} = p.{name}"))
            .collect::<Vec<_>>()
            .join(" AND ");
        connection.execute_batch(&format!(
            "UPDATE {ROWS} SET {filled} FROM ( \
               SELECT d.*, p.pnu, p.pnu_basis, p.{reason} AS pnu_unresolved_reason, \
                      CASE WHEN c.pnu IS NOT NULL THEN 1 ELSE a.candidate_count END AS pnu_candidate_count, \
                      CASE WHEN c.pnu IS NOT NULL THEN left(c.pnu, 10) ELSE o.jibun_code END AS legal_dong_code, a.register_pnu \
               FROM object_unplaced d JOIN {found} p USING (_row) JOIN place_code_result c USING (_row) \
                    JOIN place_offers o USING (_row) LEFT JOIN place_address_result a USING (_row) \
             ) p WHERE {same}; \
             DROP TABLE object_unplaced;"
        ))?;
        Ok(())
    }

    /// Whether the SQL gives the table's column `name`: a load writes some, and the resolver fills those of a parcel.
    fn of_sql(&self, name: &str) -> bool {
        name == SOURCE_LINE_NUMBER
            || !(is_load_column(self.contract, name)
                || (self.names_a_parcel() && is_parcel_column(name)))
    }

    /// The columns the SQL `returned` are the table's, and its to give.
    fn owns(&self, returned: &[String]) -> anyhow::Result<()> {
        for column in returned {
            ensure!(
                has(self.contract, column) && self.of_sql(column),
                "the SQL of {} returns {column}, which is not its to return",
                self.contract.table_name
            );
        }
        Ok(())
    }

    /// The table's columns over those of `document`, each of its contract's type.
    fn columns(
        &self,
        object_key: &str,
        source_snapshot_id: &str,
        ingested_at: i64,
    ) -> anyhow::Result<String> {
        let columns = self.contract.columns.iter().map(|column| {
            let name = column.name;
            let value = match name {
                "source_record_id" => format!("'{object_key}'"),
                "source_snapshot_id" => format!("'{source_snapshot_id}'"),
                "ingested_at_utc" => format!("to_timestamp({ingested_at})"),
                name if self.of_sql(name) => name.to_owned(),
                // The removal column, for a row read from an object is none, and those of its parcel, not found yet.
                _ => "NULL".to_owned(),
            };
            let kind = duckdb_type(column.logical_type)
                .with_context(|| format!("{name} is {}", column.logical_type))?;
            Ok(format!("CAST({value} AS {kind}) AS {name}"))
        });
        Ok(columns.collect::<anyhow::Result<Vec<_>>>()?.join(", "))
    }

    /// The count of [`ROWS`], each with a key of its own, and of the lines they are read from.
    fn checked(&self, connection: &Connection, object_key: &str) -> anyhow::Result<(u64, u64)> {
        let key = &self.key;
        let missing = key
            .iter()
            .map(|column| format!("{column} IS NULL"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let (rows, keyless, keys, lines): (i64, i64, i64, i64) = connection.query_row(
            &format!(
                "SELECT count(*), count(*) FILTER (WHERE {missing}), count(DISTINCT ({})), \
                        count(DISTINCT {SOURCE_LINE_NUMBER}) FROM {ROWS}",
                key.join(", ")
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        ensure!(
            keyless == 0 && keys == rows,
            "{object_key}: of {rows} rows of {}, {keyless} lack a part of the key {key:?} and {} repeat one",
            self.contract.table_name,
            rows - keys
        );
        Ok((u64::try_from(rows)?, u64::try_from(lines)?))
    }
}

/// The functions every folder's SQL may call: the readers of a JSON value, and those of an address.
fn readers() -> String {
    format!("{PYTHON_VALUES_SQL}\n{}", place_identity_stage::ADDRESS_SQL)
}

/// What a list is of, of a table that appends a changed list whole; `None`: it keeps its rows by their key.
const fn lists_per(contract: &LakehouseTableContract) -> Option<&'static [&'static str]> {
    match contract.row_versions {
        LakehouseRowVersions::Editions { per, .. } => Some(per),
        _ => None,
    }
}

fn has(contract: &LakehouseTableContract, name: &str) -> bool {
    contract.columns.iter().any(|own| own.name == name)
}

fn is_parcel_column(name: &str) -> bool {
    PARCEL_COLUMNS.contains(&name) || MORE_PARCEL_COLUMNS.contains(&name)
}

#[cfg(test)]
mod tests;
