//! A dataset folder that gives one section of a document: no table holds it.
//!
//! The SQL returns a row for each place that has a value, or for each `member` of a place (a building of the lot) when a
//! document is of less than a place. This module packs the row's columns into the value's one text,
//! here and in no SQL file, holds each value to the folder's JSON Schema, and leaves a 시도's rows in a file for the writer
//! of the document's files. What it shapes counts by the engine's one version ([`super::CODE_VERSION`]).
//!
//! A field the sources say two things of, or give a text that is no number or date, stays empty, and the row names it in
//! its column `disagrees` or `unread`. The names are counted here ([`SectionRows::empty`]) and written nowhere: a customer
//! reads "not known" either way. So are those of the columns the SQL is given empty, their values out of range
//! ([`crate::dataset_columns`]). A value all of whose fields are empty is no value: its row is dropped here, so no SQL
//! has to remember that either.

use std::{collections::BTreeMap, path::Path};

use anyhow::{bail, ensure, Context};
use duckdb::Connection;
use foundation_shared_kernel::pnu::sido_range;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{parsed, DatasetStage, Definition};
use crate::{
    dataset_columns::ODD,
    duckdb_parquet_stage::{each_json_row, open_engine},
    kind_versions_parts::build_in_parts,
    kind_versions_stage::{fill, sql_dir, KindVersionsStage, RowSet},
};

/// The column of the value: the JSON text a document's file holds for the place.
pub(super) const VALUE: &str = "value";

/// The columns of `built`, by the key of the document's files: the place, and what of it the value is of.
pub(super) const BUILT_COLUMNS: &str = "place_unit VARCHAR, place_id VARCHAR, member VARCHAR, \
     value VARCHAR, other_source BOOLEAN, disagrees VARCHAR[], unread VARCHAR[]";

/// The columns a row may have beside its value, each the names of the value's fields it leaves empty: its sources say
/// two things of them, or a text that is no number or date. The name of a field within another is `outer.inner`.
const EMPTY_FOR: [&str; 2] = ["disagrees", "unread"];

/// Whether a row's value says nothing.
const NOTHING: &str =
    r#"regexp_full_match(coalesce(value, 'null'), 'null|\[\]|\{("\w+":null,?)*\}')"#;

/// The most rows in a group of the file. The engine writes a group's column as one page, and who merges the sections
/// holds a page of each.
pub const ROWS_A_GROUP: usize = 10_240;

/// A value is its place's, whichever number the source wrote it under.
const BUILD_SQL: &str = "\
INSERT INTO built BY NAME \
WITH @parcels@document AS (\n@sql@\n), \
said AS (SELECT NULL::VARCHAR AS member, NULL::VARCHAR[] AS disagrees, NULL::VARCHAR[] AS unread WHERE false \
  UNION ALL BY NAME FROM document) \
SELECT place_unit, place_id, coalesce(member, '') AS member, CAST(to_json(value) AS VARCHAR) AS value, other_source, \
  disagrees, unread \
FROM (SELECT place_id, member, @value@ AS value, @other_source@ AS other_source, disagrees, unread FROM said) \
JOIN (SELECT place_id, place_unit FROM served) USING (place_id) WHERE @targets@";

/// The aggregates that take the value of one of several rows, or lay the rows beside each other.
const TAKERS: [&str; 14] = [
    "any_value",
    "arbitrary",
    "arg_max",
    "arg_min",
    "array_agg",
    "first",
    "group_concat",
    "last",
    "list",
    "listagg",
    "max_by",
    "min_by",
    "mode",
    "string_agg",
];

/// `sql` with the order of each aggregate ended in the value it takes.
///
/// Rows of one rank lie as the engine meets them, which differs from run to run: a value none of whose rows changed would
/// come out as another text. An order that ends in the value itself has no two of one rank but equal ones, and no SQL
/// file has to remember it.
pub(super) fn wholly_ordered(sql: &str) -> anyhow::Result<String> {
    let engine = open_engine(None, None)?;
    let mut statement = parsed(&engine, sql)?;
    end_orders(&mut statement);
    Ok(engine.query_row(
        "SELECT json_deserialize_sql(CAST(? AS JSON))",
        [statement.to_string()],
        |row| row.get(0),
    )?)
}

/// [`wholly_ordered`] of a parsed statement's `node`.
fn end_orders(node: &mut Value) {
    match node {
        Value::Array(nodes) => nodes.iter_mut().for_each(end_orders),
        Value::Object(fields) => {
            fields.values_mut().for_each(end_orders);
            let takes_one = node["function_name"]
                .as_str()
                .is_some_and(|name| TAKERS.contains(&name));
            let value = node["arguments"][0]["expression"].clone();
            let orders = node
                .pointer_mut("/order_bys/orders")
                .and_then(Value::as_array_mut);
            if let Some(orders) = orders.filter(|orders| takes_one || !orders.is_empty()) {
                orders.push(json!({
                    "type": "ORDER_DEFAULT", "null_order": "ORDER_DEFAULT", "expression": value
                }));
            }
        }
        _ => {}
    }
}

/// The files a section goes to: what a day changes lies apart from what seldom does, and what a land may have thousands of
/// from both.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum DocumentFile {
    /// The land's document: what a month or a year changes.
    Slow,
    /// The land's document of what a day changes.
    Daily,
    /// The land's units.
    Unit,
    /// The prices of the units, by building.
    UnitPrice,
}

impl DocumentFile {
    /// Every one.
    pub const ALL: [Self; 4] = [Self::Slow, Self::Daily, Self::Unit, Self::UnitPrice];
}

/// What a folder says of its section beside the SQL.
#[derive(Debug)]
pub struct Section {
    /// What it is called.
    pub title: String,
    /// The file it goes to.
    pub file: DocumentFile,
    /// The sources every value is from, by the official name: the table whose as-of day is the source's.
    pub sources: BTreeMap<String, String>,
    /// Those a value is from when its row says `other_source`.
    pub other_sources: BTreeMap<String, String>,
    /// Whether the source has a row of every lot.
    pub every_parcel: bool,
    /// The JSON Schema of the value. Every field its objects name is there, one without a value null.
    pub value: Value,
    schema: jsonschema::Validator,
}

/// [`Section::sources`] and [`Section::other_sources`] of a folder, from what its inputs and its steps' name.
fn sources_of(
    definition: &Definition,
) -> anyhow::Result<(BTreeMap<String, String>, BTreeMap<String, String>)> {
    let (mut sources, mut other_sources) = (BTreeMap::new(), BTreeMap::new());
    let own = definition
        .reads
        .iter()
        .map(|(name, read)| (definition.other_sources.contains(name), read));
    let of_steps = definition
        .steps
        .values()
        .flat_map(|step| step.reads.values());
    for (other, read) in own.chain(of_steps.map(|read| (false, read))) {
        let (Some(source), Some(table)) = (&read.source, &read.table) else {
            ensure!(!other, "an input of another source names it");
            continue;
        };
        let held = if other {
            &mut other_sources
        } else {
            &mut sources
        };
        ensure!(
            held.insert(source.clone(), table.clone()).is_none(),
            "{source} is the source of two inputs: one of them has its as-of day"
        );
    }
    ensure!(
        !sources.is_empty(),
        "no input names the source of the values"
    );
    Ok((sources, other_sources))
}

/// What a 시도 of a section came to.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct SectionRows {
    /// How many rows its file has.
    pub rows: u64,
    /// How many places leave each field empty, by why: `disagrees` when the sources say two things of it, `unread` when
    /// they say what is no number or date. Of `odd`, a value out of its range, it is the column of an input,
    /// `<input>.<column>`.
    pub empty: BTreeMap<&'static str, BTreeMap<String, u64>>,
}

/// Writes to `file` what [`DatasetStage::section_rows`] does of a 시도 none of whose places changed: no row.
///
/// # Errors
/// `DuckDB` cannot write it.
pub fn no_rows(connection: &Connection, file: &Path) -> anyhow::Result<()> {
    Ok(connection.execute_batch(&format!(
        "COPY (SELECT NULL::VARCHAR AS key, NULL::VARCHAR AS value, NULL::BOOLEAN AS other_source WHERE false) \
         TO '{}' (FORMAT parquet);",
        sql_dir(file)?
    ))?)
}

/// `schema` with every field of its objects required and, when `alone`, no other let in. The SQL gives an object whole, so
/// a field that is missing or unsaid is a mistake of the folder's SQL or of its `value`.
fn whole(schema: &Value, alone: bool) -> Value {
    let mut said = schema.clone();
    if let Some(fields) = schema["properties"].as_object() {
        said["required"] = fields.keys().cloned().collect();
        for (name, field) in fields {
            said["properties"][name] = whole(field, alone);
        }
        if alone {
            said["additionalProperties"] = false.into();
        }
    }
    if let Some(items) = schema.get("items") {
        said["items"] = whole(items, alone);
    }
    said
}

/// Whether the value `schema` tells of has the field `name`.
fn has_field(schema: &Value, name: &str) -> bool {
    name.split('.')
        .try_fold(schema, |held, field| {
            held.get("items").unwrap_or(held)["properties"].get(field)
        })
        .is_some()
}

impl Section {
    /// # Errors
    /// The definition names what only a table has, no source, an other source that is no input, or a `value` that is no
    /// JSON Schema.
    pub(super) fn of(definition: &Definition) -> anyhow::Result<Self> {
        let title = definition.title.clone().context("a section has a title")?;
        let file = definition.file.context("a section goes to a file")?;
        let value = definition.value.as_ref().context("a section has a value")?;
        ensure!(
            definition.key.is_empty()
                && definition.removed_when.is_none()
                && definition.parcel.is_none(),
            "{title} is a section of a document: its key is the place, and no table holds it"
        );
        for name in &definition.other_sources {
            ensure!(
                definition.reads.contains_key(name),
                "{title}: the other source {name} is no input"
            );
        }
        let (sources, other_sources) = sources_of(definition).with_context(|| title.clone())?;
        let schema = jsonschema::validator_for(&whole(value, true))
            .map_err(|error| anyhow::anyhow!("{title}: its value is no JSON Schema: {error}"))?;
        Ok(Self {
            title,
            file,
            sources,
            other_sources,
            every_parcel: definition.every_parcel,
            value: whole(value, false),
            schema,
        })
    }

    /// The statement of [`KindVersionsStage::build`], but for what the run fills in.
    pub(super) fn build_sql(&self) -> String {
        let (own, other_source) = if self.other_sources.is_empty() {
            ("place_id, member, disagrees, unread", "false")
        } else {
            (
                "place_id, member, disagrees, unread, other_source",
                "other_source",
            )
        };
        let fields = format!("struct_pack(*COLUMNS(* EXCLUDE ({own})))");
        let value = if self.value["type"] == "object" {
            fields.as_str()
        } else {
            VALUE
        };
        fill(
            BUILD_SQL,
            &[("value", value), ("other_source", other_source)],
        )
    }

    /// Refuses `built` when a value is not what the schema says.
    fn hold(&self, connection: &Connection) -> anyhow::Result<()> {
        let mut refused = 0_u64;
        let mut first = None;
        each_json_row(
            connection,
            "SELECT place_id, CAST(value AS JSON) AS value FROM built",
            |row| {
                let row: Value = serde_json::from_str(&row).context("a row is not JSON")?;
                if let Err(why) = self.schema.validate(&row[VALUE]) {
                    refused += 1;
                    first.get_or_insert_with(|| {
                        format!("{}: {why} at {}", row["place_id"], why.instance_path())
                    });
                }
                Ok(())
            },
        )?;
        ensure!(
            refused == 0,
            "{}: {refused} values are not what its folder says, the first of place {}",
            self.title,
            first.unwrap_or_default()
        );
        Ok(())
    }

    /// How many places of `built` leave each field empty for `why`.
    fn empty_for(
        &self,
        connection: &Connection,
        why: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        let mut statement = connection.prepare(&format!(
            "SELECT field, count(*)::UBIGINT FROM (SELECT unnest(list_distinct({why})) AS field FROM built) \
             GROUP BY field"
        ))?;
        let fields = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<BTreeMap<String, u64>, _>>()?;
        if let Some(other) = fields.keys().find(|field| !has_field(&self.value, field)) {
            bail!(
                "{}: its {why} names {other}, no field of its value",
                self.title
            );
        }
        Ok(fields)
    }
}

impl DatasetStage {
    /// What the folder says of its section.
    #[must_use]
    pub const fn section(&self) -> &Section {
        &self.section
    }

    /// How many places have each column of an input empty, its value out of range: of all, or of the `targets`.
    fn odd(&self, connection: &Connection, all: bool) -> anyhow::Result<BTreeMap<String, u64>> {
        let of = if all {
            ""
        } else {
            "SEMI JOIN targets USING (place_id)"
        };
        let mut found = BTreeMap::new();
        let told = |set: &&RowSet| set.columns.iter().any(|(_, column)| *column == ODD);
        for input in self.reads.iter().filter(told) {
            let input = input.name;
            let mut statement = connection.prepare(&format!(
                "SELECT '{input}.' || field, count(DISTINCT place_id)::UBIGINT \
                 FROM (SELECT place_id, unnest({ODD}) AS field FROM {input} {of}) GROUP BY field"
            ))?;
            let fields = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<BTreeMap<String, u64>, _>>()?;
            found.extend(fields);
        }
        Ok(found)
    }

    /// Builds the section of the places born in `sido`, as `load_region` left them, and writes its rows to the Parquet
    /// file `file`: `key` (the 동 the place was born in, the place, then its `member`), in whose order they lie, `value`
    /// and `other_source`.
    ///
    /// Of a 시도 built `whole` they are the places that have a value, and one without a row has none. Else they are of the
    /// places `targets` names: each has a row under its own key, of no value when it has none, and that row takes the
    /// place of all the place had, its members' too.
    ///
    /// # Errors
    /// Refuses, writing nothing, a place or a member of it with two values, one the schema refuses and what the folder's
    /// own checks do.
    pub fn section_rows(
        &self,
        connection: &Connection,
        sido: &str,
        whole: bool,
        file: &Path,
    ) -> anyhow::Result<SectionRows> {
        let section = &self.section;
        let title = &section.title;
        build_in_parts(self, connection, whole, "0", "0")?;
        let twice: i64 = connection.query_row(
            "SELECT count(*) - count(DISTINCT (place_id, member)) FROM built",
            [],
            |row| row.get(0),
        )?;
        ensure!(
            twice == 0,
            "{title}: 시도 {sido} has {twice} values more than places"
        );
        let mut empty = EMPTY_FOR
            .into_iter()
            .map(|why| Ok((why, section.empty_for(connection, why)?)))
            .collect::<anyhow::Result<BTreeMap<_, _>>>()?;
        empty.insert(ODD, self.odd(connection, whole)?);
        connection.execute_batch(&format!("DELETE FROM built WHERE {NOTHING};"))?;
        section.hold(connection)?;
        for check in self.result_checks() {
            let breaches: i64 = connection.query_row(&check.sql, [], |row| row.get(0))?;
            ensure!(
                breaches == 0,
                "{title}: 시도 {sido} breaks {}, {breaches} times",
                check.name
            );
        }
        let rows = if whole {
            "SELECT place_unit || place_id || member AS key, value, other_source FROM built"
                .to_owned()
        } else {
            let of_sido =
                sido_range("place_unit", sido).with_context(|| format!("{sido:?} is no 시도"))?;
            format!(
                "SELECT place_unit || place_id || member AS key, value, coalesce(other_source, false) AS other_source \
                 FROM (SELECT place_unit, place_id, '' AS member FROM targets \
                       UNION SELECT place_unit, place_id, member FROM built) \
                 LEFT JOIN built USING (place_unit, place_id, member) WHERE {of_sido}"
            )
        };
        let file = sql_dir(file)?;
        connection.execute_batch(&format!(
            "COPY ({rows} ORDER BY key) TO '{file}' (FORMAT parquet, COMPRESSION zstd, ROW_GROUP_SIZE {ROWS_A_GROUP});"
        ))?;
        let rows = connection.query_row(
            &format!("SELECT count(*)::UBIGINT FROM read_parquet('{file}')"),
            [],
            |row| row.get(0),
        )?;
        Ok(SectionRows { rows, empty })
    }
}
