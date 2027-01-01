//! A dataset folder whose table no PNU cuts (`split: whole`), as a whole-table lane's stage.
//!
//! The SQL returns the table's own columns and reads each input's current rows by the name the
//! definition gives it. A number a source wrote becomes its place through `door`
//! (`place_door::door_sql`), and an address the places it names through `place_named`
//! (`place_named/named.sql`), each of which the driver gives the SQL that reads it. The build's stamps and the
//! digest are written here once, and every row is held to its contract: a required column holds a
//! value.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{
    LakehouseRowVersions, LakehouseTableContract, TableName, GOLD_VERSIONS_DIGEST_COLUMN,
    GOLD_VERSIONS_REMOVAL_COLUMN, GOLD_VERSION_SEQ_COLUMN,
};

use crate::{
    dataset_stage::{columns_of, contract, folder_file, is_free, reads_only, Definition, Split},
    duckdb_parquet_stage::{duckdb_type, with_contract_columns, LAKEHOUSE_CATALOG},
    input_source::{InputPins, Source},
    kind_versions_stage::is_plain,
    place_door::{self, CODES_SOURCE, DOOR, NUMBERS_SOURCE},
    place_id_join::PLACES_SOURCE,
    place_identity_stage::DONG_NAME_TABLE,
    place_named::{self, NAMED},
    row_fold::content_columns,
    whole_table_stage::{WholeBuilt, WholeTableStage},
};

/// The version of the rows this module shapes: raise it in the change that changes a row here.
pub const CODE_VERSION: &str = "1";

/// The stamp a table may carry beside `source_snapshot_id`: the snapshots of the inputs it was built from.
const INPUT_SNAPSHOTS: &str = "iceberg_snapshot_id";

/// One input: the name the SQL reads it under, its table and the columns.
#[derive(Debug)]
struct Input {
    name: String,
    table: &'static str,
    columns: Vec<&'static str>,
}

/// A dataset folder the whole-table driver can build.
#[derive(Debug)]
pub struct WholeDataset {
    contract: &'static LakehouseTableContract,
    inputs: Vec<Input>,
    sql: &'static str,
    /// Whether the SQL reads [`DOOR`].
    through_door: bool,
    /// Whether the SQL asks [`NAMED`].
    asks_names: bool,
}

impl WholeDataset {
    /// The dataset `definition` (the text of `dataset.yaml`) with the folder's SQL `files`.
    ///
    /// # Errors
    /// Refuses what [`crate::dataset_stage::DatasetStage::of`] does of a definition's names, a key other than the
    /// table's own, and a field only a table cut by 시도 has: the SQL shapes its own tables in its `WITH`.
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
            parcel,
            renumbering_reissues,
            documents_of,
            ..
        } = Definition::read(definition)?;
        let contract = contract(&table)?;
        let own_key = contract.current_row_latest().map(|latest| latest.key);
        ensure!(
            split == Split::Whole
                && contracts.is_empty()
                && functions.is_empty()
                && steps.is_empty()
                && removed_when.is_none()
                && parcel.is_none()
                && renumbering_reissues.is_empty()
                && documents_of.is_empty(),
            "{table} is built whole: it names its reads and its sql"
        );
        ensure!(
            own_key.is_some_and(|own| own.iter().eq(key.iter())),
            "{table}: the key {key:?} is not the contract's {own_key:?}"
        );
        let inputs = reads
            .into_iter()
            .map(|(name, read)| {
                is_free(&name)?;
                ensure!(
                    read.lookup.is_none() && !read.columns.is_empty(),
                    "{name}: a whole table reads a table's current rows, by the columns it names"
                );
                let (table, columns) = columns_of(&read)?;
                Ok(Input {
                    name,
                    table,
                    columns,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let sql = folder_file(&table, files, &sql)?;
        let given = inputs
            .iter()
            .map(|input| input.name.as_str())
            .chain([DOOR, NAMED])
            .collect();
        let read = reads_only(sql, &given).with_context(|| format!("the SQL of {table}"))?;
        let dataset = Self {
            contract,
            through_door: read.contains(DOOR),
            asks_names: read.contains(NAMED),
            inputs,
            sql,
        };
        ensure!(
            !dataset.through_door || !dataset.numbered().is_empty(),
            "{table}: {DOOR} is of the numbers its reads hold in a column pnu, and none reads one"
        );
        Ok(dataset)
    }

    /// The inputs whose rows a source wrote under a number.
    fn numbered(&self) -> Vec<&str> {
        self.inputs
            .iter()
            .filter(|input| input.columns.contains(&"pnu"))
            .map(|input| input.name.as_str())
            .collect()
    }

    /// Leaves `built`: the whole table in the contract's columns, from `source`.
    ///
    /// # Errors
    /// An input cannot be read, the SQL fails or returns other columns than the table's, or a row holds nothing in a
    /// required column.
    pub fn build_from(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        inputs_snapshots: &str,
        published_at_utc: &str,
    ) -> anyhow::Result<u64> {
        let table = self.contract.table_name;
        ensure!(
            is_plain(published_at_utc)
                && inputs_snapshots
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-/".contains(&byte)),
            "the stamps {inputs_snapshots:?} and {published_at_utc:?} are not plain ids"
        );
        let mut given = self
            .inputs
            .iter()
            .map(|input| {
                let rows = current_rows(connection, source, input)?;
                Ok(format!("{} AS MATERIALIZED ({rows})", input.name))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        if self.through_door {
            let door = place_door::door_sql(connection, source, &self.numbered())?;
            given.push(format!("{DOOR} AS MATERIALIZED ({door})"));
        }
        if self.asks_names {
            let names = Input {
                name: String::new(),
                table: DONG_NAME_TABLE.as_str(),
                columns: place_named::NAME_COLUMNS.to_vec(),
            };
            let names = current_rows(connection, source, &names)?;
            let codes = source.of(CODES_SOURCE.as_str())?;
            place_named::load(connection, &format!("({names})"), &codes)?;
        }
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE document AS WITH {} FROM (\n{}\n);",
                given.join(", "),
                self.sql
            ))
            .with_context(|| format!("the SQL of {table}"))?;
        let (typed, columns, nulls) =
            self.columns(&returned(connection)?, inputs_snapshots, published_at_utc)?;
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TABLE built AS SELECT {columns} FROM (SELECT {typed} FROM document); \
                 DROP TABLE document;"
            ))
            .with_context(|| format!("the columns of {table}"))?;
        let (rows, nulls): (i64, String) = connection.query_row(
            &format!("SELECT count(*), concat_ws(', ', {nulls}) FROM built"),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        ensure!(
            nulls.is_empty(),
            "{table}: rows hold nothing in the required {nulls}"
        );
        Ok(u64::try_from(rows)?)
    }

    /// Of the SQL's `returned` columns: each as its contract's type, the table's columns over those, and per required
    /// one its name when a row of it is null.
    fn columns(
        &self,
        returned: &[String],
        inputs_snapshots: &str,
        published_at_utc: &str,
    ) -> anyhow::Result<(String, String, String)> {
        const SOURCE: &str = "source_snapshot_id";
        let own_source = returned.iter().any(|column| column == SOURCE);
        let content: Vec<_> = content_columns(self.contract)
            .into_iter()
            .filter(|column| *column != INPUT_SNAPSHOTS)
            .collect();
        for column in returned {
            ensure!(
                content.contains(&column.as_str()) || column == SOURCE,
                "the SQL of {} returns {column}, which is not the table's to return",
                self.contract.table_name
            );
        }
        let digested = content
            .iter()
            .map(|column| format!("'{column}': {column}"))
            .collect::<Vec<_>>()
            .join(", ");
        let (mut typed, mut columns, mut nulls) = (Vec::new(), Vec::new(), Vec::new());
        for column in self.contract.columns {
            let name = column.name;
            // The driver writes these two when it appends.
            if [GOLD_VERSION_SEQ_COLUMN, GOLD_VERSIONS_REMOVAL_COLUMN].contains(&name) {
                continue;
            }
            let kind = duckdb_type(column.logical_type)
                .with_context(|| format!("{name} is {}", column.logical_type))?;
            columns.push(match name {
                GOLD_VERSIONS_DIGEST_COLUMN => {
                    format!("sha256(to_json({{{digested}}})::VARCHAR) AS {name}")
                }
                "published_at_utc" => format!("CAST('{published_at_utc}' AS {kind}) AS {name}"),
                SOURCE if !own_source => format!("'{inputs_snapshots}' AS {name}"),
                INPUT_SNAPSHOTS => format!("'{inputs_snapshots}' AS {name}"),
                _ => {
                    typed.push(format!("CAST({name} AS {kind}) AS {name}"));
                    name.to_owned()
                }
            });
            if column.required {
                nulls.push(format!(
                    "CASE WHEN count(*) FILTER (WHERE {name} IS NULL) > 0 THEN '{name}' END"
                ));
            }
        }
        Ok((typed.join(", "), columns.join(", "), nulls.join(", ")))
    }
}

/// The columns the dataset's SQL returned.
pub(crate) fn returned(connection: &Connection) -> anyhow::Result<Vec<String>> {
    Ok(connection
        .prepare("SELECT column_name FROM duckdb_columns() WHERE table_name = 'document'")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

/// The current rows of `input` by its contract's rule: the newest row per key, the newest edition, or every row of a
/// table whose load replaces them.
fn current_rows(
    connection: &Connection,
    source: &Source<'_>,
    input: &Input,
) -> anyhow::Result<String> {
    let contract = contract(input.table)?;
    if contract.current_row_latest().is_some() {
        return source.current_rows_sql(connection, contract, &input.columns, "TRUE");
    }
    let read = with_contract_columns(connection, contract, &source.current(input.table)?)?;
    if matches!(contract.row_versions, LakehouseRowVersions::Replaced { .. }) {
        return Ok(format!("SELECT {} FROM {read}", input.columns.join(", ")));
    }
    contract
        .newest_edition_sql(&read, &input.columns, "TRUE")
        .with_context(|| format!("{} names no current rows", input.table))
}

impl WholeTableStage for WholeDataset {
    fn inputs(&self) -> Vec<&'static str> {
        let mut tables: Vec<_> = self.inputs.iter().map(|input| input.table).collect();
        let door = [PLACES_SOURCE, NUMBERS_SOURCE, CODES_SOURCE];
        let names = [DONG_NAME_TABLE, CODES_SOURCE];
        for table in door
            .into_iter()
            .filter(|_| self.through_door)
            .chain(names.into_iter().filter(|_| self.asks_names))
            .map(TableName::as_str)
        {
            if !tables.contains(&table) {
                tables.push(table);
            }
        }
        tables
    }

    fn build(
        &self,
        connection: &Connection,
        pins: &BTreeMap<String, i64>,
        published_at_utc: &str,
    ) -> anyhow::Result<WholeBuilt> {
        let pins = InputPins(pins.clone());
        let source_snapshot_id = self
            .inputs()
            .into_iter()
            .map(|table| pins.of(table).map(|pin| pin.to_string()))
            .collect::<anyhow::Result<Vec<_>>>()?
            .join("/");
        let source = Source::Pinned {
            catalog: LAKEHOUSE_CATALOG,
            pins: &pins,
        };
        Ok(WholeBuilt {
            rows: self.build_from(connection, &source, &source_snapshot_id, published_at_utc)?,
            source_snapshot_id,
        })
    }
}

#[cfg(test)]
mod tests;
