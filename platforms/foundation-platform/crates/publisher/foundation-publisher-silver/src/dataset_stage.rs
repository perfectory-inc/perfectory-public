//! A dataset folder as a stage of the parcel kinds' driver.
//!
//! `dataset.yaml` names the table, what it reads and the SQL file that shapes a document; this module
//! gives that to the driver as a [`KindVersionsStage`]. The SQL returns the table's own columns and
//! reads each input by the name the definition gives it. What every table carries beside them (the
//! place id, the digest, the build's stamps) is written here once, so no SQL file names it.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{
    industrial_complex_lakehouse_contract_by_table_name, LakehouseTableContract,
    GOLD_VERSIONS_REMOVAL_COLUMN, GOLD_VERSION_SEQ_COLUMN,
};
use serde::Deserialize;

use crate::{
    duckdb_parquet_stage::duckdb_type,
    kind_versions_stage::{
        fill, is_plain, KindVersionsStage, RowSet, CODE_CHANGE_SOURCE, PARCEL_SOURCE, PLACE_IDS,
    },
    place_id_join::BRIDGE_SOURCE,
    row_fold::content_columns,
};

/// The version of the rows this module shapes: raise it in the change that changes a row here.
pub const CODE_VERSION: &str = "1";

/// The columns of a content row this module or the driver writes, not the dataset's SQL.
const WRITTEN_HERE: [&str; 4] = ["attached_via", "place_id", "place_unit", "place_code_until"];

const BUILD_SQL: &str = "\
INSERT INTO built BY NAME \
WITH document AS (\n@sql@\n) \
SELECT document.*, CAST(NULL AS VARCHAR) AS attached_via, places.place_id, \
  CASE WHEN places.place_id IS NULL THEN sha256(to_json({@content@})::VARCHAR) \
    ELSE sha256(to_json({@content@, 'place_id': places.place_id})::VARCHAR) END AS row_digest, \
  '@source_snapshot_id@' AS source_snapshot_id, '@published_at_utc@' AS published_at_utc \
FROM document LEFT JOIN @place_ids@ places USING (pnu) WHERE @targets@";

/// `dataset.yaml`. The list of its fields is closed: an unknown one is refused.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    /// The table the dataset writes.
    table: String,
    /// The table's row key.
    key: Vec<String>,
    /// How a run is cut into the parts that carry state.
    split: Split,
    /// Each input by the name the SQL reads it under.
    reads: BTreeMap<String, Read>,
    /// The file of the statement that returns the table's own columns.
    sql: String,
}

/// The cuts a run knows.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Split {
    /// By 시도, the first two digits of the PNU.
    Sido,
}

/// One input: a table's current rows, and the columns the SQL reads of them beside `pnu`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    table: String,
    columns: Vec<String>,
}

/// A dataset folder the driver can build.
#[derive(Debug)]
pub struct DatasetStage {
    contract: &'static LakehouseTableContract,
    section: &'static str,
    reads: Vec<RowSet>,
    sql: &'static str,
}

/// The 총괄표제부 of each parcel (`datasets/by-pnu/register-masters`).
///
/// # Errors
/// The folder's definition is refused ([`DatasetStage::of`]).
pub fn register_masters() -> anyhow::Result<DatasetStage> {
    DatasetStage::of(
        include_str!("../../../../datasets/by-pnu/register-masters/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/by-pnu/register-masters/document.sql"),
        )],
    )
}

fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contract_by_table_name(table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

impl DatasetStage {
    /// The dataset `definition` (the text of `dataset.yaml`) with the folder's SQL `files`.
    ///
    /// # Errors
    /// Refuses an unknown field, a table or column no contract holds, a key other than the parcel or
    /// other than the table's own, an input name SQL cannot read, and a SQL file the folder lacks.
    pub fn of(definition: &str, files: &[(&str, &'static str)]) -> anyhow::Result<Self> {
        let Definition {
            table,
            key,
            split: Split::Sido,
            reads,
            sql,
        } = serde_saphyr::from_str(definition).context("dataset.yaml")?;
        let contract = contract(&table)?;
        let own_key = contract.current_row_latest().map(|latest| latest.key);
        ensure!(
            key == ["pnu"] && own_key == Some(&["pnu"]),
            "{table} is split by 시도, so its key is the parcel's [pnu]: not {key:?}, the contract's is {own_key:?}"
        );
        let section = content_columns(contract)
            .into_iter()
            .find(|column| column.ends_with("_json"))
            .with_context(|| format!("{table} has no document column (*_json)"))?;
        ensure!(!reads.is_empty(), "{table} reads nothing");
        let reads = reads
            .into_iter()
            .map(|(name, read)| row_set(name, &read))
            .collect::<anyhow::Result<_>>()?;
        let sql = files
            .iter()
            .find(|(file, _)| *file == sql)
            .map(|(_, text)| *text)
            .with_context(|| format!("{table}: the folder has no {sql}"))?;
        Ok(Self {
            contract,
            section,
            reads,
            sql,
        })
    }

    /// The columns the SQL returns: the table's content but what is written here.
    fn returned(&self) -> Vec<&'static str> {
        content_columns(self.contract)
            .into_iter()
            .filter(|column| !WRITTEN_HERE.contains(column))
            .collect()
    }
}

fn row_set(name: String, read: &Read) -> anyhow::Result<RowSet> {
    ensure!(
        name.starts_with(|first: char| first.is_ascii_lowercase())
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
        "the input name {name:?} is not lowercase letters and _"
    );
    let source = contract(&read.table)?;
    let columns = read
        .columns
        .iter()
        .map(|wanted| {
            source
                .columns
                .iter()
                .map(|column| column.name)
                .find(|column| column == wanted)
                .with_context(|| format!("{} has no column {wanted}", read.table))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(RowSet {
        // The driver names tables by `&'static str`; a definition is read once a process.
        name: Box::leak(name.into_boxed_str()),
        source: source.table_name.as_str(),
        pnu: "pnu",
        columns: columns
            .iter()
            .map(|column| (format!("m.{column}"), *column))
            .collect(),
        reads: columns,
        joins: Vec::new(),
        prepared: false,
        distinct: false,
    })
}

impl KindVersionsStage for DatasetStage {
    fn section_column(&self) -> &'static str {
        self.section
    }

    fn inputs(&self) -> Vec<&'static str> {
        let mut inputs = vec![PARCEL_SOURCE.as_str()];
        inputs.extend(self.reads.iter().map(|read| read.source));
        inputs.extend([CODE_CHANGE_SOURCE.as_str(), BRIDGE_SOURCE.as_str()]);
        inputs
    }

    fn row_sets(&self) -> Vec<RowSet> {
        self.reads.clone()
    }

    fn carries_place_id(&self) -> bool {
        true
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        // The driver adds the place's unit and code period after the build, and the version columns
        // when it appends.
        let columns = self
            .contract
            .columns
            .iter()
            .filter(|column| {
                ![
                    "place_unit",
                    "place_code_until",
                    GOLD_VERSION_SEQ_COLUMN,
                    GOLD_VERSIONS_REMOVAL_COLUMN,
                ]
                .contains(&column.name)
            })
            .map(|column| {
                duckdb_type(column.logical_type)
                    .map(|kind| format!("{} {kind}", column.name))
                    .with_context(|| format!("{} is {}", column.name, column.logical_type))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE built ({});",
            columns.join(", ")
        ))?;
        Ok(())
    }

    fn build(
        &self,
        connection: &Connection,
        all: bool,
        source_snapshot_id: &str,
        published_at_utc: &str,
    ) -> anyhow::Result<()> {
        ensure!(
            is_plain(source_snapshot_id) && is_plain(published_at_utc),
            "the stamps {source_snapshot_id:?} and {published_at_utc:?} are not plain ids"
        );
        let content = self
            .returned()
            .iter()
            .map(|column| format!("'{column}': {column}"))
            .collect::<Vec<_>>()
            .join(", ");
        let targets = if all {
            "TRUE"
        } else {
            "pnu IN (SELECT pnu FROM targets)"
        };
        connection
            .execute_batch(&fill(
                BUILD_SQL,
                &[
                    ("content", &content),
                    ("source_snapshot_id", source_snapshot_id),
                    ("published_at_utc", published_at_utc),
                    ("place_ids", PLACE_IDS),
                    ("targets", targets),
                    // Last: nothing in the file's text is a placeholder.
                    ("sql", self.sql),
                ],
            ))
            .with_context(|| format!("the SQL of {}", self.contract.table_name))
    }
}

#[cfg(test)]
mod tests;
