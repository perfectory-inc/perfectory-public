//! What a dataset folder says, and the one that gives a section of a document as a stage of the driver that builds by place.
//!
//! `dataset.yaml` names what a folder reads and the SQL file that shapes its rows, which reads each input by the name the
//! definition gives it. Of a section ([`section`]) this module gives that to the driver as a [`KindVersionsStage`]. A folder
//! that writes a table is built by [`crate::dataset_whole`] or [`crate::dataset_object`], its definition and its SQL held to
//! the rules here.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{
    industrial_complex_lakehouse_contract_by_table_name, LakehouseRowVersions,
    LakehouseTableContract,
};
use serde::Deserialize;
use serde_json::json;
use serde_json::Value;

use self::section::wholly_ordered;
pub(crate) use self::section::ROWS_A_GROUP;
pub use self::section::{no_rows, DocumentFile, Section, SectionRows};
use crate::{
    dataset_columns::{Column, Held, Tables, ODD},
    dataset_folders::tables,
    duckdb_parquet_stage::{open_engine, with_contract_columns},
    input_source::Source,
    kind_versions_stage::{
        current_rows_query, elapsed, fill, input_places_check, is_plain, KindVersionsStage,
        ResultCheck, RowSet, BASE_SUFFIX, PLACES_SOURCE,
    },
    place_door::{self, CODES_SOURCE, DOOR, DOOR_NAMES, NUMBERS_SOURCE},
    row_fold::changed_keys_sql,
};

mod section;

/// The version of the rows this module shapes: raise it in the change that changes a row here.
pub const CODE_VERSION: &str = "1";

/// The tables the driver and this module leave beside the inputs: no input takes one's name.
const TAKEN_NAMES: [&str; 6] = ["source", "document", "places", "built", "targets", ASKED];

/// The places a build was asked for a document of ([`Definition::documents_of`]), part by part: of a partial run, those of
/// its targets.
const ASKED: &str = "documents_asked";

/// The most rows a lookup holds: it is one table for the nation, in memory.
// acceptance-gates: what a prepared table may hold in memory, not a bound on data.
const LOOKUP_BOUND: i64 = 100_000;

/// The function that tells a text names a person, and the file of its words. That file also says which columns a source
/// may write such a text in ([`Definition::name_columns`]): a folder is given them empty there.
pub(crate) const NAMES_A_PERSON: &str = "names_a_person";
const PERSON_NAME_WORDS: &str = "config/person-name-words.contract.json";

/// `dataset.yaml`. The list of its fields is closed: an unknown one is refused.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definition {
    /// The table the dataset writes; a section of a document ([`Self::value`]) lies in none.
    #[serde(default)]
    pub(crate) table: String,
    /// The table's row key.
    #[serde(default)]
    pub(crate) key: Vec<String>,
    /// How the table is built.
    pub(crate) split: Option<Split>,
    /// What its columns can mean, by name ([`crate::dataset_columns`]).
    #[serde(default)]
    pub(crate) columns: BTreeMap<String, Column>,
    /// Each input by the name the SQL reads it under.
    #[serde(default)]
    pub(crate) reads: BTreeMap<String, Read>,
    /// Each contract file the SQL takes a fact from, by the name it reads it under: one row, whose `document` is the
    /// file. A fact a contract holds (a code list, a rule's number) is read there and spelled in no SQL.
    #[serde(default)]
    pub(crate) contracts: BTreeMap<String, String>,
    /// Each function the folder's SQL calls, by its name: the file that makes it. A rule more than one SQL needs is
    /// written there once. `@name@` in the file is the contract file `name`, a JSON literal.
    #[serde(default)]
    pub(crate) functions: BTreeMap<String, String>,
    /// Each table made once, before the parts are cut, by the name the SQL reads it under.
    #[serde(default)]
    pub(crate) steps: BTreeMap<String, StepDefinition>,
    /// The file of the statement that returns the table's own columns, or a section's row of each place.
    #[serde(default = "document_sql")]
    pub(crate) sql: String,
    /// The file of the statement that says which part of the table an object read to its end: a key of that part the
    /// object does not hold has left the source. It returns one row, `whole`, when the object is the whole list, and no
    /// row when it is not. Only of a table cut by object whose contract names a removal column.
    pub(crate) removed_when: Option<String>,
    /// The file of the statement that tells what each row's parcel is found by, from the table's own columns alone
    /// ([`crate::dataset_object`]). Only of a table cut by object.
    pub(crate) parcel: Option<String>,
    /// The steps whose places are the section's, no more and no fewer ([`input_places_check`]): of one whose places leave
    /// it when their source takes them off its list, which no count of values tells from a loss. Only of a section.
    #[serde(default)]
    pub(crate) documents_of: Vec<String>,
    /// What the section is called.
    pub(crate) title: Option<String>,
    /// The file of the document it goes to.
    pub(crate) file: Option<DocumentFile>,
    /// The JSON Schema of its value. The SQL returns an object's fields, each as a column, and any other value as `value`.
    pub(crate) value: Option<Value>,
    /// The inputs of a second source, whose word a place has where the first has no row of it: the SQL says so of each
    /// row (`other_source`).
    #[serde(default)]
    pub(crate) other_sources: Vec<String>,
    /// Whether its source has a row of every lot: one without is then not received yet, and not without any.
    #[serde(default)]
    pub(crate) every_parcel: bool,
}

fn document_sql() -> String {
    "document.sql".to_owned()
}

impl Definition {
    /// # Errors
    /// The text is no definition, names a field that is none, or is neither a table's nor a section's.
    pub(crate) fn read(text: &str) -> anyhow::Result<Self> {
        let read: Self = serde_saphyr::from_str(text).context("dataset.yaml")?;
        let section = read.value.is_some();
        ensure!(
            section == read.table.is_empty()
                && section == (read.split.is_none() && read.columns.is_empty())
                && section == read.title.is_some()
                && section == read.file.is_some()
                && (section
                    || (read.other_sources.is_empty()
                        && !read.every_parcel
                        && read.reads.values().all(|read| read.source.is_none()))),
            "a folder writes a table, by its split, says what a table's columns mean, or gives a section of a document by \
             its title, file and value"
        );
        ensure!(
            section || read.split.is_some() || read.every_read().next().is_none(),
            "a folder that only says what its table's columns mean reads nothing"
        );
        ensure!(
            read.reads.values().all(|read| !read.every_version),
            "only a step reads every version of a table"
        );
        Ok(read)
    }

    /// The columns the folder reads, `<table>.<column>` each, that `words` ([`PERSON_NAME_WORDS`]) says may name a person.
    ///
    /// # Errors
    /// `words` is not that file, or a lookup reads such a column: it is given its table's rows as they are.
    pub(crate) fn name_columns(&self, words: &str) -> anyhow::Result<BTreeSet<String>> {
        #[derive(Deserialize)]
        struct Words {
            columns: BTreeMap<String, BTreeSet<String>>,
        }
        let Words { columns } = serde_json::from_str(words).context(PERSON_NAME_WORDS)?;
        let mut named = BTreeSet::new();
        for read in self.every_read() {
            let table = read.table.as_deref().unwrap_or_default();
            let Some(held) = columns.get(table) else {
                continue;
            };
            let columns = read.columns.iter().chain(&read.as_written);
            for column in columns.filter(|column| held.contains(*column)) {
                ensure!(
                    read.lookup.is_none(),
                    "{table}.{column} may name a person: no lookup reads it"
                );
                named.insert(format!("{table}.{column}"));
            }
        }
        Ok(named)
    }

    /// Its inputs and its steps'.
    pub(crate) fn every_read(&self) -> impl Iterator<Item = &Read> {
        let of_steps = self.steps.values().flat_map(|step| step.reads.values());
        self.reads.values().chain(of_steps)
    }
}

/// How a folder's table is built.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Split {
    /// Not cut: a table no PNU keys, built in one pass ([`crate::dataset_whole`]).
    Whole,
    /// By the Bronze object its rows are read from ([`crate::dataset_object`]).
    Object,
}

/// One input: a table's current rows, and the columns the SQL reads of them beside `pnu`. The parcels
/// are the served ones, by their `pnu` alone. Or the lines of a Bronze object, and the fields of a line it reads.
///
/// A section's SQL reads `place_id` in `pnu`'s stead, and a table whose key is the lot gives a place the rows of one
/// number. An input that names `pnu` among its columns gives those of every number the place has held,
/// each with the number its source wrote; the parcels have the one each place shows.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Read {
    pub(crate) table: Option<String>,
    /// The Bronze source the lines are of, by its ledger's slug: only a table cut by object reads one.
    pub(crate) bronze: Option<String>,
    /// Those to show: one with a range is given empty where its value is out of it.
    #[serde(default)]
    pub(crate) columns: Vec<String>,
    /// Those read whatever their range, to ask whether two rows are of one thing.
    #[serde(default)]
    pub(crate) as_written: Vec<String>,
    /// The official name of the source it is of, by which a document says whose word a value is and as of which day: on one
    /// input of each source of a section, the one whose as-of day is the source's.
    pub(crate) source: Option<String>,
    /// How a table of no parcel (a code list) becomes the one the SQL reads.
    pub(crate) lookup: Option<LookupDefinition>,
    /// Whether the SQL reads every version the table keeps of its rows, their removals too, and not the current ones
    /// alone: only a step's, to tell what changed from one to the next.
    #[serde(default)]
    pub(crate) every_version: bool,
}

impl Read {
    /// Its columns to show that have a range.
    pub(crate) fn held<'a>(&self, tables: &'a Tables) -> BTreeMap<&'static str, &'a Held> {
        let table = self.table.as_deref().unwrap_or_default();
        let held = tables.get(table).into_iter().flatten();
        held.filter(|(column, _)| self.columns.iter().any(|shown| shown == *column))
            .map(|(column, held)| (*column, held))
            .collect()
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LookupDefinition {
    /// Its key, by the name the parcels' rows also give it: a key whose row changed names the parcels to build again.
    key: String,
    /// The file of the statement that shapes it from `source`, the table's current rows.
    sql: String,
}

/// A table of parcels no input holds as it is: a row that lies on two parcels, or one that reaches its parcel through
/// another table. It holds a row once.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StepDefinition {
    /// Each input by the name the step's SQL reads it under: the `columns` named here of a table's current rows, or of
    /// [every version](Read::every_version) of them, the whole nation's.
    reads: BTreeMap<String, Read>,
    /// The file of the statement that returns `pnu` and `columns`.
    sql: String,
    /// The columns the dataset's SQL reads of it beside `pnu`.
    columns: Vec<String>,
}

/// [`StepDefinition`], its tables and columns held by their contracts.
#[derive(Debug)]
struct Step {
    /// The view its row set reads.
    view: &'static str,
    inputs: Vec<StepInput>,
    /// The rows of the contract files its SQL may read.
    contracts: Vec<String>,
    sql: String,
    /// Whether the SQL reads [`DOOR`], for another lot its rows name.
    follows: bool,
}

/// What a step reads of a table, by the name its SQL has for it.
#[derive(Debug)]
struct StepInput {
    name: String,
    table: &'static str,
    given: Given,
    every_version: bool,
}

/// What an input gives the SQL of its table's row `m`.
#[derive(Debug)]
struct Given {
    /// The table's columns it takes.
    reads: Vec<&'static str>,
    /// Each column the SQL reads, after the expression that is it.
    columns: Vec<(String, &'static str)>,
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

/// The folder of a section, as the driver builds it.
#[derive(Debug)]
pub struct DatasetStage {
    section: Section,
    /// The name the SQL reads the served parcels under, when it does.
    parcels: Option<String>,
    reads: Vec<RowSet>,
    lookups: Vec<Lookup>,
    /// The statements that make the functions the SQL calls.
    functions: Vec<String>,
    steps: Vec<Step>,
    sql: String,
    documents_of: Vec<String>,
    /// The columns of [`Definition::name_columns`].
    hidden: BTreeSet<String>,
}

/// The table functions a folder's SQL may call: those that read nothing from outside the statement.
const PURE_TABLE_FUNCTIONS: [&str; 3] = ["generate_series", "range", "unnest"];

/// Each contract file as a JSON literal, under the name the SQL reads it by. `taken` says whether an input has the name.
pub(crate) fn contract_literals(
    contracts: BTreeMap<String, String>,
    taken: impl Fn(&str) -> bool,
    file: &impl Fn(&str) -> anyhow::Result<&'static str>,
) -> anyhow::Result<BTreeMap<String, String>> {
    contracts
        .into_iter()
        .map(|(name, path)| {
            is_free(&name)?;
            ensure!(!taken(&name), "{name} is both a contract and an input");
            // Read and written again: a file that is no JSON is refused here, not by the build that reads it.
            let held: Value = serde_json::from_str(file(&path)?).with_context(|| path)?;
            let literal = format!("CAST('{}' AS JSON)", held.to_string().replace('\'', "''"));
            Ok((name, literal))
        })
        .collect()
}

/// The `WITH` entry of each contract file of [`contract_literals`]: one row, its `document`.
pub(crate) fn contract_rows(literals: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    literals
        .iter()
        .map(|(name, literal)| {
            let row = format!("{name} AS (SELECT {literal} AS document)");
            (name.clone(), row)
        })
        .collect()
}

/// The statement that makes each function of `functions`, the contract files `held` filled in. `given` are the names the
/// folder's SQL reads its inputs by, and `every_sql` is that SQL. `held_already` makes the functions its session has.
pub(crate) fn functions_of<'a>(
    functions: &BTreeMap<String, String>,
    held: &BTreeMap<String, String>,
    given: &BTreeSet<&str>,
    every_sql: impl Iterator<Item = &'a str>,
    file: &impl Fn(&str) -> anyhow::Result<&'static str>,
    held_already: &str,
) -> anyhow::Result<Vec<String>> {
    if functions.is_empty() {
        return Ok(Vec::new());
    }
    let engine = open_engine(None, None)?;
    engine.execute_batch(held_already)?;
    let mut called = BTreeSet::new();
    for sql in every_sql {
        called.extend(calls(&engine, sql)?);
    }
    let known = |name: &str| -> anyhow::Result<(i64, i64)> {
        Ok(engine.query_row(
            "SELECT count(*) FILTER (WHERE function_name = ?), count(*) FILTER (WHERE NOT internal) \
             FROM duckdb_functions()",
            [name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    };
    let contracts: Vec<_> = held
        .iter()
        .map(|(name, literal)| (name.as_str(), literal.as_str()))
        .collect();
    let texts = functions
        .iter()
        .map(|(name, path)| Ok((name.as_str(), file(path)?)))
        .collect::<anyhow::Result<BTreeMap<_, _>>>()?;
    let calls_of = |name: &str, of: &str| texts[name].contains(&format!("{of}("));
    // DuckDB binds what a function calls when it is made: those it calls go before it.
    let mut order: Vec<&str> = Vec::new();
    while order.len() < texts.len() {
        let next = texts
            .keys()
            .find(|name| {
                !order.contains(name)
                    && texts
                        .keys()
                        .all(|of| of == *name || order.contains(of) || !calls_of(name, of))
            })
            .with_context(|| format!("the functions {functions:?} call one another"))?;
        order.push(next);
    }
    order
        .into_iter()
        .map(|name| {
            let path = &functions[name];
            is_free(name)?;
            let (own, all) = known(name)?;
            ensure!(
                own == 0 && !given.contains(name),
                "{name} is a function already, an input or a contract"
            );
            ensure!(
                called.contains(name) || texts.keys().any(|by| *by != name && calls_of(by, name)),
                "no SQL of the folder calls {name}"
            );
            let text = texts[name];
            ensure!(
                !held
                    .keys()
                    .fold(text.to_owned(), |text, name| text
                        .replace(&format!("@{name}@"), ""))
                    .contains('@'),
                "{path} names a contract file the folder does not"
            );
            let sql = fill(text, &contracts);
            engine.execute_batch(&sql).with_context(|| path.clone())?;
            ensure!(
                known(name)? == (1, all + 1),
                "{path} makes the function {name} and nothing else"
            );
            Ok(sql)
        })
        .collect()
}

/// The functions `sql` calls.
fn calls(engine: &Connection, sql: &str) -> anyhow::Result<BTreeSet<String>> {
    let mut called = engine.prepare(
        "SELECT DISTINCT unnest(json_extract_string(json_serialize_sql(CAST(? AS VARCHAR)), '$..function_name'))",
    )?;
    let called = called.query_map([sql], |row| row.get(0))?;
    Ok(called.collect::<Result<_, _>>()?)
}

/// `sql` with the `WITH` entries `given` beside it.
fn beside(sql: &str, given: &[String]) -> String {
    if given.is_empty() {
        return sql.to_owned();
    }
    format!("WITH {} FROM (\n{sql}\n)", given.join(", "))
}

/// The statement `sql`, as `engine` parses it.
fn parsed(engine: &Connection, sql: &str) -> anyhow::Result<Value> {
    let parsed: String = engine.query_row(
        "SELECT CAST(json_serialize_sql(CAST(? AS VARCHAR)) AS VARCHAR)",
        [sql],
        |row| row.get(0),
    )?;
    let parsed: Value = serde_json::from_str(&parsed)?;
    ensure!(
        parsed["error"] == false,
        "not one SELECT: {}",
        parsed["error_message"]
    );
    Ok(parsed)
}

/// Refuses `sql` when it reads anything but `inputs` and its own `WITH` names: a table by its catalog's
/// name, a file, or a function that opens one. The session it runs in has the lakehouse attached. Returns the names it
/// reads.
pub(crate) fn reads_only(sql: &str, inputs: &BTreeSet<&str>) -> anyhow::Result<BTreeSet<String>> {
    let parsed = parsed(&open_engine(None, None)?, sql)?;
    let (mut read, mut own) = (BTreeSet::new(), BTreeSet::new());
    names_in(&parsed, &mut read, &mut own);
    let others: Vec<_> = read
        .iter()
        .filter(|name| !inputs.contains(name.as_str()) && !own.contains(*name))
        .collect();
    ensure!(
        others.is_empty(),
        "reads {others:?}, which dataset.yaml does not give it: it gives {inputs:?}"
    );
    Ok(read)
}

/// Every table and table function `node` of a parsed statement reads, and the names its `WITH`s give.
fn names_in(node: &Value, read: &mut BTreeSet<String>, own: &mut BTreeSet<String>) {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    match node {
        Value::Array(nodes) => nodes.iter().for_each(|node| names_in(node, read, own)),
        Value::Object(fields) => {
            match fields.get("type").and_then(Value::as_str) {
                Some("BASE_TABLE") => {
                    let name = ["catalog_name", "schema_name", "table_name"]
                        .map(|part| text(&node[part]))
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>();
                    read.insert(name.join("."));
                }
                Some("TABLE_FUNCTION") => {
                    let name = text(&node["function"]["function_name"]);
                    if !PURE_TABLE_FUNCTIONS.contains(&name.as_str()) {
                        read.insert(format!("{name}()"));
                    }
                }
                _ => {}
            }
            for given in node["cte_map"]["map"].as_array().into_iter().flatten() {
                own.insert(text(&given["key"]));
            }
            fields.values().for_each(|node| names_in(node, read, own));
        }
        _ => {}
    }
}

/// Refuses an input name that SQL cannot read as it is or that the driver gives another table.
pub(crate) fn is_free(name: &str) -> anyhow::Result<()> {
    ensure!(
        name.bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
            && name.starts_with(|first: char| first.is_ascii_lowercase())
            && !TAKEN_NAMES.contains(&name)
            && !DOOR_NAMES.contains(&name),
        "the input name {name:?} is not lowercase letters and _, or is one of {TAKEN_NAMES:?} and {DOOR_NAMES:?}"
    );
    Ok(())
}

pub(crate) fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contract_by_table_name(table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// The text of the folder's SQL file `wanted`.
pub(crate) fn folder_file(
    table: &str,
    files: &[(&str, &'static str)],
    wanted: &str,
) -> anyhow::Result<&'static str> {
    files
        .iter()
        .find(|(file, _)| *file == wanted)
        .map(|(_, text)| *text)
        .with_context(|| format!("{table}: the folder has no {wanted}"))
}

impl DatasetStage {
    /// The dataset `definition` (the text of `dataset.yaml`) with the folder's SQL `files`.
    ///
    /// # Errors
    /// Refuses a definition that is no section's, an unknown field, a table or column no contract holds, an input name SQL
    /// cannot read or a step shares, a lookup whose key no parcel's rows hold or that reads a column with a range, and a
    /// SQL file the folder lacks or that reads what the definition does not give it ([`reads_only`]).
    pub fn of(definition: &str, files: &[(&str, &'static str)]) -> anyhow::Result<Self> {
        let definition = Definition::read(definition)?;
        let hidden = hidden_of(&definition, files)?;
        let section = Section::of(&definition)?;
        let tables = tables()?;
        let ranges: Vec<_> = definition
            .every_read()
            .flat_map(|read| read.held(tables).into_values())
            .map(|held| format!("SELECT {}", held.out))
            .collect();
        let Definition {
            reads,
            contracts,
            functions,
            steps,
            sql,
            documents_of,
            ..
        } = definition;
        let named = section.title.as_str();
        ensure!(
            documents_of.iter().all(|name| steps.contains_key(name)),
            "{named}: its documents are of {documents_of:?}, and not each is a step"
        );
        let file = |wanted: &str| folder_file(named, files, wanted);
        let taken = |name: &str| reads.contains_key(name) || steps.contains_key(name);
        let literals = contract_literals(contracts, taken, &file)?;
        let held = contract_rows(&literals);
        let (mut parcels, mut rows, mut lookups) = (None, Vec::new(), Vec::new());
        for (name, read) in reads {
            is_free(&name)?;
            ensure!(
                !steps.contains_key(&name),
                "{name} is both an input and a step"
            );
            let (source, given) = given_by(&read, &hidden, tables, None)?;
            if let Some(definition) = read.lookup {
                lookups.push(lookup_of(name, source, given.reads, definition, &file)?);
            } else if source == PLACES_SOURCE.as_str() {
                ensure!(
                    given.reads.is_empty() && parcels.is_none(),
                    "{name}: the served parcels are read once, by their pnu alone"
                );
                parcels = Some(name);
            } else {
                rows.push(row_set(name, source, given));
            }
        }
        let mut made = Vec::new();
        for (name, definition) in steps {
            let (step, set) =
                step_of(&name, definition, &hidden, tables, &held, &file).with_context(|| name)?;
            made.push(step);
            rows.push(set);
        }
        ensure!(!rows.is_empty(), "{named} reads no parcel's rows");
        keys_are_held(&lookups, &rows)?;
        let sql = file(&sql)?;
        let given = rows
            .iter()
            .map(|set| set.name)
            .chain(lookups.iter().map(|lookup| lookup.name.as_str()))
            .chain(parcels.as_deref())
            .chain(held.keys().map(String::as_str))
            .collect();
        reads_only(sql, &given).with_context(|| format!("the SQL of {named}"))?;
        let hides = (!hidden.is_empty()).then_some("SELECT names_a_person('')");
        let every_sql = made.iter().map(|step| step.sql.as_str());
        let every_sql = every_sql.chain([sql]).chain(hides);
        let every_sql = every_sql.chain(ranges.iter().map(String::as_str));
        let functions = functions_of(&functions, &literals, &given, every_sql, &file, "")?;
        let mut sql = sql.to_owned();
        for sql in made.iter_mut().map(|step| &mut step.sql).chain([&mut sql]) {
            *sql = wholly_ordered(sql)?;
        }
        let sql = beside(&sql, &held.into_values().collect::<Vec<_>>());
        Ok(Self {
            section,
            parcels,
            reads: rows,
            lookups,
            functions,
            steps: made,
            sql,
            documents_of,
            hidden,
        })
    }

    /// How many rows of `source` each hidden column names a person in.
    fn emptied(
        &self,
        connection: &Connection,
        source: &Source<'_>,
    ) -> anyhow::Result<BTreeMap<&str, u64>> {
        self.hidden
            .iter()
            .map(|name| {
                let (table, column) = name.rsplit_once('.').context("a table's column")?;
                let rows = newest_rows(connection, source, table, &[column])?;
                // Asked once of what many rows say: the registers say few names in tens of millions of rows.
                let count = connection.query_row(
                    &format!(
                        "SELECT coalesce(sum(held), 0)::UBIGINT FROM (SELECT {column}, count(*) AS held FROM ({rows}) \
                         GROUP BY {column}) WHERE {NAMES_A_PERSON}({column})"
                    ),
                    [],
                    |row| row.get(0),
                )?;
                Ok((name.as_str(), count))
            })
            .collect()
    }

    /// The places of the steps [`Definition::documents_of`] names; `None` when it names none.
    fn asked(&self) -> Option<String> {
        let steps: Vec<_> = self
            .documents_of
            .iter()
            .map(|step| format!("SELECT place_id FROM {step}"))
            .collect();
        (!steps.is_empty()).then(|| steps.join(" UNION "))
    }
}

/// The columns the SQL of `definition`'s folder is given empty where they name a person: of a folder with the function
/// that tells so. Another that reads one is refused where the folders are read (`dataset_folders`).
fn hidden_of(
    definition: &Definition,
    files: &[(&str, &'static str)],
) -> anyhow::Result<BTreeSet<String>> {
    if !definition.functions.contains_key(NAMES_A_PERSON) {
        return Ok(BTreeSet::new());
    }
    let named = definition.title.as_deref().unwrap_or_default();
    definition.name_columns(folder_file(named, files, PERSON_NAME_WORDS)?)
}

/// `column` of `table`, read as `text`, as the SQL is given it: one of `hidden` is empty where it names a person.
fn shown(hidden: &BTreeSet<String>, table: &str, column: &str, text: String) -> String {
    if hidden.contains(&format!("{table}.{column}")) {
        format!("CASE WHEN NOT {NAMES_A_PERSON}({text}) THEN {text} END")
    } else {
        text
    }
}

/// The code list `name`, shaped by the folder's SQL.
fn lookup_of(
    name: String,
    source: &'static str,
    columns: Vec<&'static str>,
    LookupDefinition { key, sql }: LookupDefinition,
    file: &impl Fn(&str) -> anyhow::Result<&'static str>,
) -> anyhow::Result<Lookup> {
    ensure!(
        is_plain(&key),
        "{name}: the key {key:?} is not a plain name"
    );
    let sql = file(&sql)?;
    reads_only(sql, &BTreeSet::from(["source"])).with_context(|| name.clone())?;
    Ok(Lookup {
        name,
        source,
        columns,
        key,
        sql,
    })
}

/// Refuses a lookup whose key no parcel's rows hold.
fn keys_are_held(lookups: &[Lookup], rows: &[RowSet]) -> anyhow::Result<()> {
    for Lookup { name, key, .. } in lookups {
        ensure!(
            rows.iter().any(|set| set.reads.contains(&key.as_str())),
            "{name}: no parcel's rows hold its key {key}"
        );
    }
    Ok(())
}

/// The table of `read`, and what it gives the SQL: a column empty where it names a person, of one `hidden` names, or
/// where its value is out of range, and then the names of the latter ([`ODD`]). `step` is the SQL file of the step that
/// reads it.
fn given_by(
    read: &Read,
    hidden: &BTreeSet<String>,
    tables: &Tables,
    step: Option<&str>,
) -> anyhow::Result<(&'static str, Given)> {
    let (table, reads) = columns_of(read)?;
    let held = read.held(tables);
    ensure!(
        read.lookup.is_none() || held.is_empty(),
        "{table}: a lookup is given its rows as they are, and no column with a range"
    );
    let (mut columns, mut odd) = (Vec::new(), Vec::new());
    for column in &reads {
        let mut given = shown(hidden, table, column, format!("m.{column}"));
        if let Some(Held { out, step: by }) = held.get(column) {
            ensure!(
                by.is_none() || by.as_deref() == step,
                "{table}.{column} is set beside another table by {by:?}: that step reads it, or it is read as written"
            );
            given = format!("CASE WHEN {out} THEN NULL ELSE {given} END");
            odd.push(format!("CASE WHEN {out} THEN '{column}' END"));
        }
        columns.push((given, *column));
    }
    if !odd.is_empty() {
        let names = odd.join(", ");
        let names = format!("[each FOR each IN [{names}] IF each IS NOT NULL]");
        columns.push((names, ODD));
    }
    Ok((table, Given { reads, columns }))
}

/// The table `read` names and the columns it reads, each held by its contract.
pub(crate) fn columns_of(read: &Read) -> anyhow::Result<(&'static str, Vec<&'static str>)> {
    let table = read
        .table
        .as_deref()
        .filter(|_| read.bronze.is_none())
        .context("an input here is a table, not a Bronze source")?;
    let source = contract(table)?;
    ensure!(
        read.columns
            .iter()
            .all(|column| !read.as_written.contains(column)),
        "{table}: a column is read either to show or as written"
    );
    let columns = read
        .columns
        .iter()
        .chain(&read.as_written)
        .map(|wanted| {
            source
                .columns
                .iter()
                .map(|column| column.name)
                .find(|column| column == wanted)
                .with_context(|| format!("{table} has no column {wanted}"))
        })
        .collect::<anyhow::Result<_>>()?;
    Ok((source.table_name.as_str(), columns))
}

/// The step `name` and the row set the dataset's SQL reads of it. Its inputs are given as [`given_by`] says; `contracts`
/// are the rows of the contract files.
fn step_of(
    name: &str,
    definition: StepDefinition,
    hidden: &BTreeSet<String>,
    tables: &Tables,
    contracts: &BTreeMap<String, String>,
    file: &impl Fn(&str) -> anyhow::Result<&'static str>,
) -> anyhow::Result<(Step, RowSet)> {
    is_free(name)?;
    let mut inputs = Vec::new();
    for (name, read) in definition.reads {
        is_free(&name)?;
        ensure!(
            read.lookup.is_none() && !read.columns.is_empty() && !contracts.contains_key(&name),
            "{name}: a step reads a table's rows, by the columns it names, under a name no contract has"
        );
        let (table, given) = given_by(&read, hidden, tables, Some(&definition.sql))?;
        ensure!(
            read.held(tables).is_empty() || definition.columns.iter().any(|column| column == ODD),
            "{name}: a value out of range is counted, so the step returns the {ODD} it is given"
        );
        inputs.push(StepInput {
            name,
            table,
            given,
            every_version: read.every_version,
        });
    }
    let sql = file(&definition.sql)?;
    let given = inputs
        .iter()
        .map(|input| input.name.as_str())
        .chain(contracts.keys().map(String::as_str))
        .chain([DOOR])
        .collect();
    let follows = reads_only(sql, &given)?.contains(DOOR);
    for column in &definition.columns {
        ensure!(
            is_plain(column),
            "the column {column:?} is not a plain name"
        );
    }
    let view = kept(format!("{name}_step"));
    let reads: Vec<_> = definition.columns.into_iter().map(kept).collect();
    let columns = reads.iter().map(|column| (format!("m.{column}"), *column));
    let columns = columns.collect();
    let door = place_door::TABLES.iter().map(|table| table.as_str());
    let of_door = door.filter(|_| follows);
    let set = RowSet {
        prepared: Some(
            inputs
                .iter()
                .map(|input| input.table)
                .chain(of_door)
                .collect(),
        ),
        distinct: true,
        ..row_set(name.to_owned(), view, Given { reads, columns })
    };
    let contracts = contracts.values().cloned().collect();
    Ok((
        Step {
            view,
            inputs,
            contracts,
            sql: sql.to_owned(),
            follows,
        },
        set,
    ))
}

/// The current rows of `table`: its newest edition, or its newest row per key.
fn newest_rows(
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

/// Every row `table` keeps: each version of its rows, and their removals.
fn every_row(
    connection: &Connection,
    source: &Source<'_>,
    table: &str,
    columns: &[&str],
) -> anyhow::Result<String> {
    let read = with_contract_columns(connection, contract(table)?, &source.of(table)?)?;
    Ok(format!("SELECT {} FROM {read}", columns.join(", ")))
}

/// The view of `table`'s rows the steps read, its current ones or those of [every version](Read::every_version)
/// ([`DatasetStage::read_shared`]).
fn step_table(table: &str, every_version: bool) -> String {
    let rows = if every_version {
        "every_version"
    } else {
        "current"
    };
    format!("{}_{rows}_of_steps", table.replace('.', "_"))
}

/// `name` for as long as the process lives: the driver names tables and fields by `&'static str`, and a
/// folder's definition is read once a process (`dataset_folders`).
fn kept(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn row_set(name: String, source: &'static str, given: Given) -> RowSet {
    let Given { reads, mut columns } = given;
    columns.retain(|(_, column)| *column != "pnu");
    RowSet {
        name: kept(name),
        source,
        columns,
        reads,
        prepared: None,
        distinct: false,
    }
}

impl KindVersionsStage for DatasetStage {
    fn section_column(&self) -> &'static str {
        section::VALUE
    }

    fn inputs(&self) -> Vec<&'static str> {
        let of_rows = self.reads.iter().flat_map(RowSet::inputs).copied();
        let tables = std::iter::once(PLACES_SOURCE.as_str())
            .chain(of_rows)
            .chain(self.lookups.iter().map(|lookup| lookup.source))
            .chain([NUMBERS_SOURCE.as_str(), CODES_SOURCE.as_str()]);
        let mut inputs = Vec::new();
        for table in tables {
            // Two steps may read one table, and one that follows the door reads its tables.
            if !inputs.contains(&table) {
                inputs.push(table);
            }
        }
        inputs
    }

    fn row_sets(&self) -> Vec<RowSet> {
        self.reads.clone()
    }

    fn result_checks(&self) -> Vec<ResultCheck> {
        self.asked()
            .map(|_| input_places_check(ASKED, self.section_column()))
            .into_iter()
            .collect()
    }

    // A view per table the steps read, one of its current rows and one of every version, over the columns any of them
    // names. The registers are tens of millions of rows: one that several of the steps read this time is read from the
    // lakehouse once, into a file and not a table, which the engine would hold in memory.
    fn read_shared(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        sets: &[&RowSet],
        suffix: &str,
        dir: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        let mut tables: BTreeMap<(&'static str, bool), (BTreeSet<&'static str>, usize)> =
            BTreeMap::new();
        for step in &self.steps {
            let read_now = sets.iter().any(|set| set.source == step.view);
            for input in &step.inputs {
                let of = (input.table, input.every_version);
                let (named, readers) = tables.entry(of).or_default();
                named.extend(&input.given.reads);
                *readers += usize::from(read_now);
            }
        }
        let mut read_millis = BTreeMap::new();
        for ((table, every_version), (columns, readers)) in tables {
            let columns: Vec<_> = columns.into_iter().collect();
            let view = step_table(table, every_version);
            let mut rows = if every_version {
                every_row(connection, source, table, &columns)?
            } else {
                newest_rows(connection, source, table, &columns)?
            };
            if readers > 1 {
                let at = Instant::now();
                let file = format!("{dir}/{view}.parquet");
                connection
                    .execute_batch(&format!(
                        "COPY ({rows}) TO '{file}' (FORMAT parquet, COMPRESSION zstd);"
                    ))
                    .with_context(|| format!("reading {table} once"))?;
                *read_millis.entry(table.to_owned()).or_default() += elapsed(at);
                rows = format!("SELECT * FROM read_parquet('{file}')");
            }
            connection.execute_batch(&format!(
                "CREATE OR REPLACE TEMP VIEW {view}{suffix} AS {rows};"
            ))?;
        }
        Ok(read_millis)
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
            let rows = newest_rows(connection, source, table, columns)?;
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
        for sql in &self.functions {
            connection.execute_batch(sql)?;
        }
        for Step {
            view,
            inputs,
            contracts,
            sql,
            follows,
        } in &self.steps
        {
            let mut given = inputs
                .iter()
                .map(|input| {
                    let columns = input.given.columns.iter();
                    let columns: Vec<_> = columns
                        .map(|(given, column)| format!("{given} AS {column}"))
                        .collect();
                    let rows = step_table(input.table, input.every_version);
                    format!(
                        "{} AS (SELECT {} FROM {rows}{suffix} m)",
                        input.name,
                        columns.join(", ")
                    )
                })
                .collect::<Vec<_>>();
            given.extend(contracts.iter().cloned());
            if *follows {
                given.push(format!("{DOOR} AS (FROM {DOOR}{suffix})"));
            }
            // A view: its row set's spool reads it, once.
            connection
                .execute_batch(&format!(
                    "CREATE OR REPLACE TEMP VIEW {view}{suffix} AS {};",
                    beside(sql, &given)
                ))
                .with_context(|| format!("the SQL of {view}"))?;
        }
        if suffix.is_empty() && !self.hidden.is_empty() {
            tracing::info!(
                "gold-versions {} rows emptied of a person's name {}",
                self.section.title,
                json!(self.emptied(connection, source)?)
            );
        }
        Ok(read_millis)
    }

    fn changed_keys_sql(&self) -> Option<String> {
        let named: Vec<String> = self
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
        // A place whose number moved is found by the driver: the number is the place's own.
        (!named.is_empty()).then(|| named.join(" UNION ALL "))
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE built ({}); CREATE OR REPLACE TABLE {ASKED} (place_id VARCHAR);",
            section::BUILT_COLUMNS
        ))?;
        Ok(())
    }

    // The stamps are a table's: a document's files say what they were built from once, for every row.
    fn build(
        &self,
        connection: &Connection,
        all: bool,
        _source_snapshot_id: &str,
        _published_at_utc: &str,
    ) -> anyhow::Result<()> {
        let targets = if all {
            "TRUE"
        } else {
            "place_id IN (SELECT place_id FROM targets)"
        };
        if let Some(asked) = self.asked() {
            connection.execute_batch(&format!(
                "INSERT INTO {ASKED} SELECT place_id FROM ({asked}) WHERE {targets};"
            ))?;
        }
        let parcels = self.parcels.as_ref().map_or_else(String::new, |name| {
            format!("{name} AS (SELECT place_id, pnu FROM served), ")
        });
        connection
            .execute_batch(&fill(
                &self.section.build_sql(),
                &[
                    ("targets", targets),
                    ("parcels", &parcels),
                    // Last: nothing in the file's text is a placeholder.
                    ("sql", &self.sql),
                ],
            ))
            .with_context(|| format!("the SQL of {}", self.section.title))
    }
}

#[cfg(test)]
pub(crate) mod tests;
