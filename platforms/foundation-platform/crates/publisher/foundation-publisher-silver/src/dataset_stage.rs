//! A dataset folder as a stage of the parcel kinds' driver.
//!
//! `dataset.yaml` names the table, what it reads and the SQL file that shapes a document; this module
//! gives that to the driver as a [`KindVersionsStage`]. The SQL returns the table's own columns and
//! reads each input by the name the definition gives it. What every table carries beside them (the
//! place id, the digest, the build's stamps) is written here once, so no SQL file names it. A folder that
//! gives a section of a document in a table's stead reads the same way ([`section`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

use anyhow::{ensure, Context};
use duckdb::Connection;
use foundation_publisher_core::{acceptance_gates, pipes};
use lakehouse_domain::{
    industrial_complex_lakehouse_contract_by_table_name, LakehouseRowVersions,
    LakehouseTableContract, GOLD_VERSIONS_REMOVAL_COLUMN, GOLD_VERSION_SEQ_COLUMN,
};
use serde::Deserialize;
use serde_json::json;
use serde_json::Value;

use self::section::wholly_ordered;
pub(crate) use self::section::ROWS_A_GROUP;
pub use self::section::{DocumentFile, Section, SectionRows};
use crate::{
    duckdb_parquet_stage::{duckdb_type, open_engine, with_contract_columns},
    input_source::Source,
    kind_versions_stage::{
        current_rows_query, elapsed, fill, input_places_check, is_plain, KindVersionsStage,
        ResultCheck, RowSet, BASE_SUFFIX, PLACES_SOURCE,
    },
    place_door::{CODES_SOURCE, DOOR, DOOR_NAMES, NUMBERS_SOURCE},
    row_fold::{changed_keys_sql, content_columns},
};

mod section;

/// The version of the rows this module shapes: raise it in the change that changes a row here.
pub const CODE_VERSION: &str = "1";

/// The columns of a content row this module writes, not the dataset's SQL: the place, with its number.
const WRITTEN_HERE: [&str; 3] = ["place_id", "place_unit", "pnu"];

/// The tables the driver and this module leave beside the inputs: no input takes one's name.
const TAKEN_NAMES: [&str; 6] = ["source", "document", "places", "built", "targets", ASKED];

/// What `parcels` gives beside a place and its number when a lookup is keyed by it: the 법정동 of that number.
const LEGAL_DONG_KEY: &str = "legal_dong_code";

/// The acceptance gate of the served parcels a build leaves without a 법정동 name: a code the code table does not hold,
/// said where the document is built and not by a person whose screen showed a raw code.
const CURRENT_NAME_GATE: &str = "served_parcel_current_name";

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

/// A document is its place's, and the number it shows is the place's own.
const BUILD_SQL: &str = "\
INSERT INTO built BY NAME \
WITH @parcels@document AS (\n@sql@\n) \
SELECT document.*, places.pnu, places.place_unit, \
  sha256(to_json({@content@, 'place_id': place_id, 'pnu': places.pnu, 'place_unit': places.place_unit})::VARCHAR) \
    AS row_digest, \
  '@source_snapshot_id@' AS source_snapshot_id, '@published_at_utc@' AS published_at_utc \
FROM document JOIN served places USING (place_id) WHERE @targets@";

/// `dataset.yaml`. The list of its fields is closed: an unknown one is refused.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definition {
    /// The table the dataset writes; a section of a document ([`Self::value`]) lies in none.
    #[serde(default)]
    pub(crate) table: String,
    /// The table's row key. Of a table split by 시도 it begins with `place_id`: the SQL reads and returns the place each
    /// row's number became at the door ([`crate::place_door`]).
    #[serde(default)]
    pub(crate) key: Vec<String>,
    /// How a run is cut into the parts that carry state.
    #[serde(default)]
    pub(crate) split: Split,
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
    /// The document's fields the provider issues again when a 동 is renumbered
    /// ([`KindVersionsStage::renumbering_reissues`]).
    #[serde(default)]
    pub(crate) renumbering_reissues: Vec<String>,
    /// The steps whose places are the documents', no more and no fewer ([`input_places_check`]): of a table whose rows
    /// leave when their source takes them off its list, which no count of documents tells from a loss. Only of a table
    /// kept per place.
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
                && section == read.title.is_some()
                && section == read.file.is_some()
                && (section || (read.other_sources.is_empty() && !read.every_parcel)),
            "a folder writes a table, or gives a section of a document by its title, file and value"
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
        let of_steps = self.steps.values().flat_map(|step| step.reads.values());
        let mut named = BTreeSet::new();
        for read in self.reads.values().chain(of_steps) {
            let table = read.table.as_deref().unwrap_or_default();
            let Some(held) = columns.get(table) else {
                continue;
            };
            for column in read.columns.iter().filter(|column| held.contains(*column)) {
                ensure!(
                    read.lookup.is_none(),
                    "{table}.{column} may name a person: no lookup reads it"
                );
                named.insert(format!("{table}.{column}"));
            }
        }
        Ok(named)
    }
}

/// The cuts a run knows.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Split {
    /// By 시도, the first two digits of the PNU.
    #[default]
    Sido,
    /// Not cut: a table no PNU keys, built in one pass ([`crate::dataset_whole`]).
    Whole,
    /// By the Bronze object its rows are read from ([`crate::dataset_object`]).
    Object,
}

/// One input: a table's current rows, and the columns the SQL reads of them beside `pnu`. The parcels
/// are the served ones, by their `pnu` alone. Or the lines of a Bronze object, and the fields of a line it reads.
///
/// Of a table kept per place the SQL reads `place_id` in `pnu`'s stead, and a table whose key is the lot gives a place
/// the rows of one number. An input that names `pnu` among its columns gives those of every number the place has held,
/// each with the number its source wrote; the parcels have the one each place shows.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Read {
    pub(crate) table: Option<String>,
    /// The Bronze source the lines are of, by its ledger's slug: only a table cut by object reads one.
    pub(crate) bronze: Option<String>,
    #[serde(default)]
    pub(crate) columns: Vec<String>,
    /// How a table of no parcel (a code list) becomes the one the SQL reads.
    pub(crate) lookup: Option<LookupDefinition>,
    /// Whether the SQL reads every version the table keeps of its rows, their removals too, and not the current ones
    /// alone: only a step's, to tell what changed from one to the next.
    #[serde(default)]
    pub(crate) every_version: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LookupDefinition {
    /// Its key, by the name the parcels' rows also give it, or `parcels` itself ([`LEGAL_DONG_KEY`]): a key whose row
    /// changed names the parcels to build again.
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
    columns: Vec<&'static str>,
    every_version: bool,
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
    output: Output,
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

/// What the rows of the folder's SQL become.
#[derive(Debug)]
enum Output {
    /// The rows of a Gold table, a document a place.
    Table {
        contract: &'static LakehouseTableContract,
        /// The column of the document.
        section: &'static str,
        renumbering_reissues: Vec<&'static str>,
    },
    /// The values of one section of a document.
    Section(Section),
}

impl Output {
    /// # Errors
    /// The definition of a table whose key does not begin with the place or is not the table's own, or names what only
    /// a table read from Bronze has; or what [`Section::of`] refuses.
    fn of(definition: &Definition) -> anyhow::Result<Self> {
        let Definition {
            table, key, split, ..
        } = definition;
        if definition.value.is_some() {
            return Ok(Self::Section(Section::of(definition)?));
        }
        let contract = contract(table)?;
        let own_key = contract.current_row_latest().map(|latest| latest.key);
        ensure!(
            *split == Split::Sido
                && key.first().is_some_and(|first| first == "place_id")
                && own_key.is_some_and(|own| key == own),
            "{table} is split by 시도, so its key begins with the parcel's place_id: not {key:?}, the contract's is \
             {own_key:?}"
        );
        ensure!(
            definition.removed_when.is_none() && definition.parcel.is_none(),
            "{table} is not read from Bronze objects: no key leaves it by an object, and its parcels are its key"
        );
        Ok(Self::Table {
            contract,
            section: section_of(contract)?,
            renumbering_reissues: definition
                .renumbering_reissues
                .iter()
                .cloned()
                .map(kept)
                .collect(),
        })
    }

    /// What a run calls it: the table, or the section's title.
    fn name(&self) -> &str {
        match self {
            Self::Table { contract, .. } => contract.table_name.as_str(),
            Self::Section(section) => &section.title,
        }
    }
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

/// The columns the SQL of `contract`'s table returns: the table's content but what is written here.
fn returned(contract: &LakehouseTableContract) -> Vec<&'static str> {
    content_columns(contract)
        .into_iter()
        .filter(|column| !WRITTEN_HERE.contains(column))
        .collect()
}

/// What no row may lack: the document.
fn section_of(contract: &'static LakehouseTableContract) -> anyhow::Result<&'static str> {
    content_columns(contract)
        .into_iter()
        .find(|column| column.ends_with("_json"))
        .with_context(|| format!("{} has no document column (*_json)", contract.table_name))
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
    /// Refuses an unknown field, a table or column no contract holds, a key that does not begin with the parcel or is
    /// not the table's own, an input name SQL cannot read or a step shares, a lookup whose key no parcel's rows
    /// hold, and a
    /// SQL file the folder lacks or that reads what the definition does not give it ([`reads_only`]).
    pub fn of(definition: &str, files: &[(&str, &'static str)]) -> anyhow::Result<Self> {
        let definition = Definition::read(definition)?;
        let hidden = hidden_of(&definition, files)?;
        let output = Output::of(&definition)?;
        let Definition {
            reads,
            contracts,
            functions,
            steps,
            sql,
            documents_of,
            ..
        } = definition;
        let named = output.name();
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
            let (source, columns) = columns_of(&read)?;
            if let Some(definition) = read.lookup {
                lookups.push(lookup_of(name, source, columns, definition, &file)?);
            } else if source == PLACES_SOURCE.as_str() {
                ensure!(
                    columns.is_empty() && parcels.is_none(),
                    "{name}: the served parcels are read once, by their pnu alone"
                );
                parcels = Some(name);
            } else {
                rows.push(row_set(name, source, columns, &hidden));
            }
        }
        let mut made = Vec::new();
        for (name, definition) in steps {
            let (step, set) = step_of(&name, definition, &held, &file).with_context(|| name)?;
            made.push(step);
            rows.push(set);
        }
        ensure!(!rows.is_empty(), "{named} reads no parcel's rows");
        keys_are_held(&lookups, &rows, parcels.is_some())?;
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
        let functions = functions_of(&functions, &literals, &given, every_sql, &file, "")?;
        let mut sql = sql.to_owned();
        if let Output::Section(_) = output {
            for sql in made.iter_mut().map(|step| &mut step.sql).chain([&mut sql]) {
                *sql = wholly_ordered(sql)?;
            }
        }
        let sql = beside(&sql, &held.into_values().collect::<Vec<_>>());
        Ok(Self {
            output,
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
    definition.name_columns(folder_file(&definition.table, files, PERSON_NAME_WORDS)?)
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

/// Refuses a lookup whose key no parcel's rows hold. The 법정동 is held where the served parcels are read.
fn keys_are_held(lookups: &[Lookup], rows: &[RowSet], parcels: bool) -> anyhow::Result<()> {
    for Lookup { name, key, .. } in lookups {
        ensure!(
            (key == LEGAL_DONG_KEY && parcels)
                || rows.iter().any(|set| set.reads.contains(&key.as_str())),
            "{name}: no parcel's rows hold its key {key}"
        );
    }
    Ok(())
}

/// The table `read` names and the columns it reads, each held by its contract.
pub(crate) fn columns_of(read: &Read) -> anyhow::Result<(&'static str, Vec<&'static str>)> {
    let table = read
        .table
        .as_deref()
        .filter(|_| read.bronze.is_none())
        .context("an input here is a table, not a Bronze source")?;
    let source = contract(table)?;
    let columns = read
        .columns
        .iter()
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

/// The step `name` and the row set the dataset's SQL reads of it; `contracts` are the rows of the contract files.
fn step_of(
    name: &str,
    definition: StepDefinition,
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
        let (table, columns) = columns_of(&read)?;
        inputs.push(StepInput {
            name,
            table,
            columns,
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
    let columns = definition.columns.into_iter().map(kept).collect();
    let set = RowSet {
        prepared: Some(inputs.iter().map(|input| input.table).collect()),
        distinct: true,
        ..row_set(name.to_owned(), view, columns, &BTreeSet::new())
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

fn row_set(
    name: String,
    source: &'static str,
    columns: Vec<&'static str>,
    hidden: &BTreeSet<String>,
) -> RowSet {
    RowSet {
        name: kept(name),
        source,
        columns: columns
            .iter()
            .filter(|column| **column != "pnu")
            .map(|column| {
                let read = shown(hidden, source, column, format!("m.{column}"));
                (read, *column)
            })
            .collect(),
        reads: columns,
        prepared: None,
        distinct: false,
    }
}

impl KindVersionsStage for DatasetStage {
    fn section_column(&self) -> &'static str {
        match &self.output {
            Output::Table { section, .. } => section,
            Output::Section(_) => section::VALUE,
        }
    }

    fn renumbering_reissues(&self) -> &[&'static str] {
        match &self.output {
            Output::Table {
                renumbering_reissues,
                ..
            } => renumbering_reissues,
            Output::Section(_) => &[],
        }
    }

    fn inputs(&self) -> Vec<&'static str> {
        let mut inputs = vec![PLACES_SOURCE.as_str()];
        for table in self.reads.iter().flat_map(RowSet::inputs) {
            // Two steps may read one table.
            if !inputs.contains(table) {
                inputs.push(table);
            }
        }
        inputs.extend(self.lookups.iter().map(|lookup| lookup.source));
        inputs.extend([NUMBERS_SOURCE.as_str(), CODES_SOURCE.as_str()]);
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
                named.extend(&input.columns);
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
                    let columns: Vec<_> = input
                        .columns
                        .iter()
                        .map(|column| {
                            let text = (*column).to_owned();
                            let read = shown(&self.hidden, input.table, column, text);
                            format!("{read} AS {column}")
                        })
                        .collect();
                    let rows = step_table(input.table, input.every_version);
                    format!(
                        "{} AS (SELECT {} FROM {rows}{suffix})",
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
                self.output.name(),
                json!(self.emptied(connection, source)?)
            );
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
                    "SELECT pnu FROM read_parquet('@dir@/served{side}/*/*.parquet', \
                     hive_partitioning = false) WHERE substr(pnu, 1, 10) IN ({moved})"
                ));
            }
        }
        // A place whose number moved is found by the driver: the number is the place's own.
        (!named.is_empty()).then(|| named.join(" UNION ALL "))
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        let columns = match &self.output {
            // The driver adds the version columns when it appends.
            Output::Table { contract, .. } => contract
                .columns
                .iter()
                .filter(|column| {
                    ![GOLD_VERSION_SEQ_COLUMN, GOLD_VERSIONS_REMOVAL_COLUMN].contains(&column.name)
                })
                .map(|column| {
                    duckdb_type(column.logical_type)
                        .map(|kind| format!("{} {kind}", column.name))
                        .with_context(|| format!("{} is {}", column.name, column.logical_type))
                })
                .collect::<anyhow::Result<Vec<_>>>()?
                .join(", "),
            Output::Section(_) => section::BUILT_COLUMNS.to_owned(),
        };
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE built ({columns}); CREATE OR REPLACE TABLE {ASKED} (place_id VARCHAR);"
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
            format!(
                "{name} AS (SELECT place_id, pnu, substr(pnu, 1, 10) AS {LEGAL_DONG_KEY} FROM served), "
            )
        });
        let into_built = match &self.output {
            Output::Table { contract, .. } => {
                let content = returned(contract)
                    .iter()
                    .map(|column| format!("'{column}': {column}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                fill(
                    BUILD_SQL,
                    &[
                        ("content", &content),
                        ("source_snapshot_id", source_snapshot_id),
                        ("published_at_utc", published_at_utc),
                    ],
                )
            }
            Output::Section(section) => section.build_sql(),
        };
        connection
            .execute_batch(&fill(
                &into_built,
                &[
                    ("targets", targets),
                    ("parcels", &parcels),
                    // Last: nothing in the file's text is a placeholder.
                    ("sql", &self.sql),
                ],
            ))
            .with_context(|| format!("the SQL of {}", self.output.name()))?;
        self.lookups
            .iter()
            .find(|lookup| lookup.key == LEGAL_DONG_KEY)
            .map_or(Ok(()), |names| {
                judge_current_names(connection, self.output.name(), &names.name)
            })
    }
}

/// Reports per 시도 how many served parcels the build leaves without a 법정동 name
/// ([`CURRENT_NAME_GATE`]).
///
/// It counts every served parcel of the 시도, not only those a partial run builds again; the documents
/// serve as built.
#[allow(clippy::cast_precision_loss)] // parcel counts far below 2^52
fn judge_current_names(connection: &Connection, table: &str, names: &str) -> anyhow::Result<()> {
    let bound = acceptance_gates::threshold(CURRENT_NAME_GATE, "unnamed_parcels")?;
    for (sido, served, relabelled, unnamed) in current_names(connection, names)? {
        pipes::gate_verdict(
            CURRENT_NAME_GATE,
            table,
            bound.admits(unnamed as f64),
            [
                ("sido".to_owned(), json!(sido)),
                ("served".to_owned(), json!(served)),
                ("relabelled".to_owned(), json!(relabelled)),
                ("unnamed".to_owned(), json!(unnamed)),
                ("bound".to_owned(), json!(bound.to_string())),
            ],
        )?;
    }
    Ok(())
}

/// Per 시도 of the loaded served parcels: how many, how many are shown in another 동 than the one their place was born
/// under, and how many find no name in `names`, the lookup keyed by the 법정동.
fn current_names(
    connection: &Connection,
    names: &str,
) -> anyhow::Result<Vec<(String, i64, i64, i64)>> {
    Ok(connection
        .prepare(&format!(
            "SELECT sido, count(*), count(moved), count(*) FILTER (WHERE names.{LEGAL_DONG_KEY} IS NULL) \
             FROM (SELECT substr(place_unit, 1, 2) AS sido, substr(pnu, 1, 10) AS shown, \
                     nullif(substr(pnu, 1, 10), place_unit) AS moved FROM served) \
             LEFT JOIN (SELECT DISTINCT {LEGAL_DONG_KEY} FROM {names}) names ON names.{LEGAL_DONG_KEY} = shown \
             GROUP BY 1 ORDER BY 1"
        ))?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?)
}

#[cfg(test)]
pub(crate) mod tests;
