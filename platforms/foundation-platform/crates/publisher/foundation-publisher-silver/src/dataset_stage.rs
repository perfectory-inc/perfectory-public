//! A dataset folder as a stage of the parcel kinds' driver.
//!
//! `dataset.yaml` names the table, what it reads and the SQL file that shapes a document; this module
//! gives that to the driver as a [`KindVersionsStage`]. The SQL returns the table's own columns and
//! reads each input by the name the definition gives it. What every table carries beside them (the
//! place id, the digest, the build's stamps) is written here once, so no SQL file names it.

use std::{collections::BTreeMap, time::Instant};

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{
    industrial_complex_lakehouse_contract_by_table_name, LakehouseRowVersions,
    LakehouseTableContract, GOLD_VERSIONS_REMOVAL_COLUMN, GOLD_VERSION_SEQ_COLUMN,
};
use serde::Deserialize;

use crate::{
    duckdb_parquet_stage::{duckdb_type, with_contract_columns},
    kind_versions_stage::{
        current_rows_query, elapsed, fill, is_plain, KindVersionsStage, RowSet, BASE_SUFFIX,
        CODE_CHANGE_SOURCE, PLACES_SOURCE, PLACE_IDS,
    },
    parcel_nearby_stage::Source,
    place_id_join::{official_pnus_sql, BRIDGE_SOURCE},
    row_fold::{changed_keys_sql, content_columns},
};

/// The version of the rows this module shapes: raise it in the change that changes a row here.
pub const CODE_VERSION: &str = "1";

/// The columns of a content row this module or the driver writes, not the dataset's SQL.
const WRITTEN_HERE: [&str; 4] = ["attached_via", "place_id", "place_unit", "place_code_until"];

/// The tables the driver and this module leave beside the inputs: no input takes one's name.
const TAKEN_NAMES: [&str; 7] = [
    "source", "served", "document", "places", "built", "targets", RELABELLED,
];

/// What `parcels` gives beside `pnu` when a lookup is keyed by it: the 법정동 of the parcel's latest official
/// number, the one a document shows (`place_id_join::official_pnus_sql`).
const LEGAL_DONG_KEY: &str = "legal_dong_code";

/// The parcels whose latest official number is another one, each with that number's 법정동.
const RELABELLED: &str = "relabelled";

/// The most rows a lookup holds: it is one table for the nation, in memory.
// acceptance-gates: what a prepared table may hold in memory, not a bound on data.
const LOOKUP_BOUND: i64 = 100_000;

const BUILD_SQL: &str = "\
INSERT INTO built BY NAME \
WITH @parcels@document AS (\n@sql@\n) \
SELECT document.*, @attached@places.place_id, \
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

/// One input: a table's current rows, and the columns the SQL reads of them beside `pnu`. The parcels
/// are the served ones, by their `pnu` alone.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    table: String,
    #[serde(default)]
    columns: Vec<String>,
    /// How a table of no parcel (a code list) becomes the one the SQL reads.
    lookup: Option<LookupDefinition>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LookupDefinition {
    /// Its key, by the name the parcels' rows also give it, or `parcels` itself ([`LEGAL_DONG_KEY`]): a key whose row
    /// changed names the parcels to build again.
    key: String,
    /// The file of the statement that shapes it from `source`, the table's current rows.
    sql: String,
}

/// A small table of no parcel, shaped once a read.
#[derive(Debug)]
struct Lookup {
    name: String,
    source: &'static str,
    columns: Vec<&'static str>,
    key: String,
    sql: &'static str,
}

/// A dataset folder the driver can build.
#[derive(Debug)]
pub struct DatasetStage {
    contract: &'static LakehouseTableContract,
    section: &'static str,
    /// The name the SQL reads the served parcels under, when it does.
    parcels: Option<String>,
    reads: Vec<RowSet>,
    lookups: Vec<Lookup>,
    sql: &'static str,
}

/// The land part of each served parcel's document (`datasets/by-pnu/parcel-land`).
///
/// # Errors
/// The folder's definition is refused ([`DatasetStage::of`]).
pub fn parcel_land() -> anyhow::Result<DatasetStage> {
    DatasetStage::of(
        include_str!("../../../../datasets/by-pnu/parcel-land/dataset.yaml"),
        &[
            (
                "document.sql",
                include_str!("../../../../datasets/by-pnu/parcel-land/document.sql"),
            ),
            (
                "legal_dongs.sql",
                include_str!("../../../../datasets/by-pnu/parcel-land/legal_dongs.sql"),
            ),
            (
                "zone_anchors.sql",
                include_str!("../../../../datasets/by-pnu/parcel-land/zone_anchors.sql"),
            ),
        ],
    )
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

/// The 멸실신고 of each parcel (`datasets/by-pnu/demolitions`).
///
/// # Errors
/// The folder's definition is refused ([`DatasetStage::of`]).
pub fn demolitions() -> anyhow::Result<DatasetStage> {
    DatasetStage::of(
        include_str!("../../../../datasets/by-pnu/demolitions/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/by-pnu/demolitions/document.sql"),
        )],
    )
}

/// The 건물 에너지 of each parcel (`datasets/by-pnu/energy`).
///
/// # Errors
/// The folder's definition is refused ([`DatasetStage::of`]).
pub fn energy() -> anyhow::Result<DatasetStage> {
    DatasetStage::of(
        include_str!("../../../../datasets/by-pnu/energy/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/by-pnu/energy/document.sql"),
        )],
    )
}

/// The 등록공장 of each parcel (`datasets/by-pnu/factories`).
///
/// # Errors
/// The folder's definition is refused ([`DatasetStage::of`]).
pub fn factories() -> anyhow::Result<DatasetStage> {
    DatasetStage::of(
        include_str!("../../../../datasets/by-pnu/factories/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/by-pnu/factories/document.sql"),
        )],
    )
}

/// The 토지소유 of each parcel (`datasets/by-pnu/ownership`).
///
/// # Errors
/// The folder's definition is refused ([`DatasetStage::of`]).
pub fn ownership() -> anyhow::Result<DatasetStage> {
    DatasetStage::of(
        include_str!("../../../../datasets/by-pnu/ownership/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/by-pnu/ownership/document.sql"),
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
    /// other than the table's own, an input name SQL cannot read, a lookup whose key no parcel's rows hold, and a
    /// SQL file the folder lacks.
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
        let file = |wanted: &str| {
            files
                .iter()
                .find(|(file, _)| *file == wanted)
                .map(|(_, text)| *text)
                .with_context(|| format!("{table}: the folder has no {wanted}"))
        };
        let (mut parcels, mut rows, mut lookups) = (None, Vec::new(), Vec::new());
        for (name, read) in reads {
            ensure!(
                name.bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
                    && name.starts_with(|first: char| first.is_ascii_lowercase())
                    && !TAKEN_NAMES.contains(&name.as_str()),
                "the input name {name:?} is not lowercase letters and _, or is one of {TAKEN_NAMES:?}"
            );
            let (source, columns) = columns_of(&read)?;
            if let Some(LookupDefinition { key, sql }) = read.lookup {
                ensure!(
                    is_plain(&key),
                    "{name}: the key {key:?} is not a plain name"
                );
                let sql = file(&sql)?;
                lookups.push(Lookup {
                    name,
                    source,
                    columns,
                    key,
                    sql,
                });
            } else if source == PLACES_SOURCE.as_str() {
                ensure!(
                    columns.is_empty() && parcels.is_none(),
                    "{name}: the served parcels are read once, by their pnu alone"
                );
                parcels = Some(name);
            } else {
                rows.push(row_set(name, source, columns));
            }
        }
        ensure!(!rows.is_empty(), "{table} reads no parcel's rows");
        for lookup in &lookups {
            ensure!(
                (lookup.key == LEGAL_DONG_KEY && parcels.is_some())
                    || rows
                        .iter()
                        .any(|set| set.reads.contains(&lookup.key.as_str())),
                "{}: no parcel's rows hold its key {}",
                lookup.name,
                lookup.key
            );
        }
        let sql = file(&sql)?;
        Ok(Self {
            contract,
            section,
            parcels,
            reads: rows,
            lookups,
            sql,
        })
    }

    /// Whether the SQL reads the 법정동 of each parcel.
    fn reads_legal_dong(&self) -> bool {
        self.lookups
            .iter()
            .any(|lookup| lookup.key == LEGAL_DONG_KEY)
    }

    /// The columns the SQL returns: the table's content but what is written here.
    fn returned(&self) -> Vec<&'static str> {
        content_columns(self.contract)
            .into_iter()
            .filter(|column| !WRITTEN_HERE.contains(column))
            .collect()
    }
}

/// The table `read` names and the columns it reads, each held by its contract.
fn columns_of(read: &Read) -> anyhow::Result<(&'static str, Vec<&'static str>)> {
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
        .collect::<anyhow::Result<_>>()?;
    Ok((source.table_name.as_str(), columns))
}

/// The current rows of a lookup's table: its newest edition, or its newest row per key.
fn lookup_rows(
    connection: &Connection,
    source: &Source<'_>,
    table: &str,
    columns: &[&str],
) -> anyhow::Result<String> {
    let contract = contract(table)?;
    if matches!(contract.row_versions, LakehouseRowVersions::Editions { .. }) {
        let read = with_contract_columns(connection, contract, &source.of(table)?)?;
        return contract
            .newest_edition_sql(&read, columns, "TRUE")
            .with_context(|| {
                format!("{table} is read one pinned edition at a time, not by its newest edition")
            });
    }
    current_rows_query(connection, source, table, columns, "TRUE")
}

fn row_set(name: String, source: &'static str, columns: Vec<&'static str>) -> RowSet {
    RowSet {
        // The driver names tables by `&'static str`; a definition is read once a process.
        name: Box::leak(name.into_boxed_str()),
        source,
        pnu: "pnu",
        columns: columns
            .iter()
            .map(|column| (format!("m.{column}"), *column))
            .collect(),
        reads: columns,
        joins: Vec::new(),
        prepared: false,
        distinct: false,
    }
}

impl KindVersionsStage for DatasetStage {
    fn section_column(&self) -> &'static str {
        self.section
    }

    fn inputs(&self) -> Vec<&'static str> {
        let mut inputs = vec![PLACES_SOURCE.as_str()];
        inputs.extend(self.reads.iter().map(|read| read.source));
        inputs.extend(self.lookups.iter().map(|lookup| lookup.source));
        inputs.extend([CODE_CHANGE_SOURCE.as_str(), BRIDGE_SOURCE.as_str()]);
        inputs
    }

    fn row_sets(&self) -> Vec<RowSet> {
        self.reads.clone()
    }

    fn carries_place_id(&self) -> bool {
        true
    }

    fn prepare(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        suffix: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        let mut read_millis = BTreeMap::new();
        for Lookup {
            name,
            source: table,
            columns,
            sql,
            ..
        } in &self.lookups
        {
            let at = Instant::now();
            let rows = lookup_rows(connection, source, table, columns)?;
            connection
                .execute_batch(&format!(
                    "CREATE OR REPLACE TABLE {name}{suffix} AS WITH source AS ({rows}) FROM (\n{sql}\n);"
                ))
                .with_context(|| format!("the SQL of {name}"))?;
            let held: i64 = connection.query_row(
                &format!("SELECT count(*) FROM {name}{suffix}"),
                [],
                |row| row.get(0),
            )?;
            ensure!(
                held <= LOOKUP_BOUND,
                "{name} holds {held} rows, more than the {LOOKUP_BOUND} a lookup may"
            );
            read_millis.insert((*table).to_owned(), elapsed(at));
        }
        if self.reads_legal_dong() {
            let at = Instant::now();
            connection.execute_batch(&format!(
                "CREATE OR REPLACE TABLE {RELABELLED}{suffix} AS \
                 SELECT pnu, substr(official_pnu, 1, 10) AS {LEGAL_DONG_KEY} FROM ({});",
                official_pnus_sql(connection, source, "TRUE")?
            ))?;
            read_millis.insert(BRIDGE_SOURCE.to_string(), elapsed(at));
        }
        Ok(read_millis)
    }

    fn changed_keys_sql(&self) -> Option<String> {
        let mut named: Vec<String> = self
            .lookups
            .iter()
            .flat_map(|Lookup { name, key, .. }| {
                let moved = changed_keys_sql(&[key], name, &format!("{name}{BASE_SUFFIX}"));
                self.reads
                    .iter()
                    .filter(move |set| set.reads.contains(&key.as_str()))
                    .flat_map(|set| [set.name.to_owned(), format!("{}{BASE_SUFFIX}", set.name)])
                    .map(move |spool| {
                        format!(
                            "SELECT pnu FROM read_parquet('@dir@/{spool}/*/*.parquet', \
                             hive_partitioning = false) WHERE {key} IN ({moved})"
                        )
                    })
            })
            .collect();
        for Lookup { name, .. } in self
            .lookups
            .iter()
            .filter(|lookup| lookup.key == LEGAL_DONG_KEY)
        {
            let moved = changed_keys_sql(&[LEGAL_DONG_KEY], name, &format!("{name}{BASE_SUFFIX}"));
            for side in ["", BASE_SUFFIX] {
                named.push(format!(
                    "SELECT pnu FROM {RELABELLED}{side} WHERE {LEGAL_DONG_KEY} IN ({moved})"
                ));
                named.push(format!(
                    "SELECT pnu FROM read_parquet('@dir@/served{side}/*/*.parquet', \
                     hive_partitioning = false) WHERE substr(pnu, 1, 10) IN ({moved})"
                ));
            }
        }
        if self.reads_legal_dong() {
            named.push(changed_keys_sql(
                &["pnu"],
                RELABELLED,
                &format!("{RELABELLED}{BASE_SUFFIX}"),
            ));
        }
        (!named.is_empty()).then(|| named.join(" UNION ALL "))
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
        let parcels = self.parcels.as_ref().map_or_else(String::new, |name| {
            if self.reads_legal_dong() {
                format!(
                    "{name} AS (SELECT DISTINCT pnu, \
                     coalesce({RELABELLED}.{LEGAL_DONG_KEY}, substr(pnu, 1, 10)) AS {LEGAL_DONG_KEY} \
                     FROM served LEFT JOIN {RELABELLED} USING (pnu)), "
                )
            } else {
                format!("{name} AS (SELECT DISTINCT pnu FROM served), ")
            }
        });
        let attached = self
            .contract
            .columns
            .iter()
            .any(|column| column.name == "attached_via");
        connection
            .execute_batch(&fill(
                BUILD_SQL,
                &[
                    ("content", &content),
                    ("source_snapshot_id", source_snapshot_id),
                    ("published_at_utc", published_at_utc),
                    ("place_ids", PLACE_IDS),
                    ("targets", targets),
                    ("parcels", &parcels),
                    (
                        "attached",
                        if attached {
                            "CAST(NULL AS VARCHAR) AS attached_via, "
                        } else {
                            ""
                        },
                    ),
                    // Last: nothing in the file's text is a placeholder.
                    ("sql", self.sql),
                ],
            ))
            .with_context(|| format!("the SQL of {}", self.contract.table_name))
    }
}

#[cfg(test)]
pub(crate) mod tests;
