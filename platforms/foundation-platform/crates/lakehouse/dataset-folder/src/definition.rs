//! `dataset.yaml`: every field a dataset folder may have, and the rules that hold of one folder alone.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use anyhow::{ensure, Context};
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Map, Value};

/// The function that tells a text names a person: a folder is given such a text empty.
pub const NAMES_A_PERSON: &str = "names_a_person";
/// The file of the words it tells by, and of the columns a source may write one in ([`Definition::name_columns`]).
pub const PERSON_NAME_WORDS: &str = "config/person-name-words.contract.json";

/// `dataset.yaml`. The list of its fields is closed: an unknown one is refused.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    /// The table the dataset writes, where the folder's place does not name it ([`Self::is_placed`]); a section of a
    /// document ([`Self::value`]) lies in none.
    #[serde(default)]
    pub table: String,
    /// The table's row key.
    #[serde(default)]
    pub key: Vec<String>,
    /// How the table is built.
    pub split: Option<Split>,
    /// The publisher's Rust stage that makes the table in the SQL's stead, by its module's name less `_stage`
    /// ([`Self::stage_file`]). Only of a table built from other tables.
    pub stage: Option<String>,
    /// The publisher's command that loads a source's files into the table, by rules of its own: its SQL, or how it reads a
    /// shape ([`Loaded`](crate::Loaded)).
    pub command: Option<String>,
    /// How the rows of such a table pile up.
    pub versions: Option<Versions>,
    /// What one load of such a table brings.
    pub loads: Option<Loads>,
    /// By what the files of such a table are parted.
    #[serde(default)]
    pub partition: Vec<String>,
    /// How a write of such a table spreads its rows over files.
    #[serde(default)]
    pub distribution: Distribution,
    /// How the `pnu` such a table writes comes to be a parcel's.
    pub pnu_from: Option<String>,
    /// The order of the rows within the table's files, where it is not the key's. Of a source's file, where it is not the
    /// lot's with what tells its rows apart.
    #[serde(default)]
    pub sort: Vec<String>,
    /// The table's columns by name, in its order; of a folder that names its table, those whose range it says.
    #[serde(default)]
    pub columns: IndexMap<String, Column>,
    /// Each input by the name the SQL reads it under.
    #[serde(default)]
    pub reads: BTreeMap<String, Read>,
    /// Each contract file the SQL takes a fact from, by the name it reads it under: one row, whose `document` is the
    /// file. A fact a contract holds (a code list, a rule's number) is read there and spelled in no SQL.
    #[serde(default)]
    pub contracts: BTreeMap<String, String>,
    /// Each function the folder's SQL calls, by its name: the file that makes it. A rule more than one SQL needs is
    /// written there once. `@name@` in the file is the contract file `name`, a JSON literal.
    #[serde(default)]
    pub functions: BTreeMap<String, String>,
    /// Each table made once, before the parts are cut, by the name the SQL reads it under.
    #[serde(default)]
    pub steps: BTreeMap<String, StepDefinition>,
    /// The file of the statement that returns the table's own columns, or a section's row of each place.
    #[serde(default = "document_sql")]
    pub sql: String,
    /// The file of the statement that says which part of the table an object read to its end: a key of that part the
    /// object does not hold has left the source. It returns one row, `whole`, when the object is the whole list, and no
    /// row when it is not. Only of a table cut by object whose contract names a removal column. A list moves while its
    /// pages are read, so a key has left when two such objects in a row do not hold it.
    pub removed_when: Option<String>,
    /// Of a table whose key has left when two lists in a row do not hold it: what its last row says, in SQL over the
    /// table's columns and `compared_at` (the load's instant), when its source is done with it and one is enough. A table
    /// of `removed_when` is one; V-World's file is one when it says this, and closes a key by itself when it does not.
    pub closed_at_once_when: Option<String>,
    /// The file of the statement that tells what each row's parcel is found by, from the table's own columns alone
    /// (`dataset_object`). Only of a table cut by object.
    pub parcel: Option<String>,
    /// The steps whose places are the section's, no more and no fewer (`input_places_check`): of one whose places leave
    /// it when their source takes them off its list, which no count of values tells from a loss. Only of a section.
    #[serde(default)]
    pub documents_of: Vec<String>,
    /// What the section, or the table, is called.
    pub title: Option<String>,
    /// What one row of the table is, and what can be known from it.
    pub row: Option<String>,
    /// What a reader may look for in the table and not find, each with the table that has it.
    pub absent: Option<Vec<Absent>>,
    /// Which days the table tells of; of one built from other tables, those do.
    pub covers: Option<Covers>,
    /// What else holds of the table's current rows, beside what its columns say.
    #[serde(default)]
    pub rules: Vec<String>,
    /// The column that holds the day a row is of.
    pub as_of: Option<String>,
    /// The columns we add to the source's, and how the table's rows pile up by them.
    pub stamps: Option<Stamps>,
    /// Of a source whose daily `changes` are laid on its `full` files: the rows the full files leave out, in SQL over the
    /// table's columns. A change that gives one ends its key, as one the source itself says is gone.
    pub gone_when: Option<String>,
    /// Of the same: the columns a change that ends a row names it by, where the source leaves the key out of it.
    #[serde(default)]
    pub named_by: Vec<String>,
    /// What the source's file holds at each place no column reads, by the place from 0.
    #[serde(default)]
    pub unused: BTreeMap<usize, String>,
    /// How the folder is run. A folder that has it is a lane.
    pub run: Option<Run>,
    /// The file of the document it goes to.
    pub file: Option<DocumentFile>,
    /// The JSON Schema of its value. The SQL returns an object's fields, each as a column, and any other value as `value`.
    pub value: Option<Value>,
    /// The inputs of a second source, whose word a place has where the first has no row of it: the SQL says so of each
    /// row (`other_source`).
    #[serde(default)]
    pub other_sources: Vec<String>,
    /// Whether its source has a row of every lot: one without is then not received yet, and not without any.
    #[serde(default)]
    pub every_parcel: bool,
}

fn document_sql() -> String {
    "document.sql".to_owned()
}

impl Definition {
    /// # Errors
    /// The text is no definition, names a field that is none, or is neither a table's nor a section's, nor a run of several
    /// tables' alone.
    pub fn read(text: &str) -> anyhow::Result<Self> {
        let read: Self = serde_saphyr::from_str(text).context("dataset.yaml")?;
        if read.is_run_of_several() {
            read.says_a_run_of_several(text)?;
            return Ok(read);
        }
        let section = read.value.is_some();
        let built = read.split.is_some();
        ensure!(
            if section {
                read.table.is_empty()
                    && !built
                    && read.columns.is_empty()
                    && read.title.is_some()
                    && read.file.is_some()
            } else {
                (built || !read.columns.is_empty())
                    && read.file.is_none()
                    && read.other_sources.is_empty()
                    && !read.every_parcel
                    && read.reads.values().all(|read| read.source.is_none())
            },
            "a folder writes a table, by its split or its file, says what a table's columns mean, or gives a section of a \
             document by its title, file and value"
        );
        let loaded = read.command.is_some();
        ensure!(
            (read.stage.is_none() || built)
                && (read.sort.is_empty() || built || loaded || read.stamps.is_some())
                && (read.is_placed() || (read.stage.is_none() && !loaded && read.sort.is_empty())),
            "only a table named by its folder's place has a stage, a command or a sort: a stage builds one from others, a \
             command loads a source's files"
        );
        ensure!(
            built || read.run.as_ref().is_none_or(|run| !run.each_day),
            "each_day is of a table made from other tables: a source's files come when they come"
        );
        ensure!(
            read.stamps.is_some() || (read.gone_when.is_none() && read.named_by.is_empty()),
            "gone_when and named_by are of V-World's daily changes"
        );
        ensure!(
            read.closed_at_once_when.as_ref().is_none_or(|said| {
                !said.trim().is_empty()
                    && (read.removed_when.is_some() || read.stamps == Some(Stamps::VworldRelease))
            }),
            "closed_at_once_when is of a table two lists close a key of: one that says removed_when, or V-World's file"
        );
        ensure!(
            read.stamps == Some(Stamps::HubRelease)
                || (read
                    .columns
                    .values()
                    .all(|column| column.lot.is_none() && column.parcel_of.is_none())
                    && read.every_read().all(|read| !read.joins_broken_lines)),
            "lot, parcel_of and joins_broken_lines are of the building HUB's files: no other's rows are composed their \
             parcel's number, nor cut by a line break"
        );
        ensure!(
            loaded
                || ((read.versions.is_none() || read.stamps.is_some())
                    && read.loads.is_none()
                    && read.partition.is_empty()
                    && read.distribution == Distribution::Hash
                    && read.pnu_from.is_none()),
            "versions, loads, partition, distribution and pnu_from are of a table a command loads"
        );
        ensure!(
            section || built || read.is_placed() || read.every_read().next().is_none(),
            "a folder that only says what its table's columns mean reads nothing"
        );
        ensure!(
            read.is_placed() || read.columns.values().all(|column| column.range.is_some()),
            "a folder that names its table says of a column its range"
        );
        let said = [&read.title, &read.row]
            .map(|text| text.as_ref().is_some_and(|text| !text.trim().is_empty()));
        let told = [
            read.row.is_some(),
            read.absent.is_some(),
            read.covers.is_some(),
        ];
        ensure!(
            if read.is_placed() {
                said == [true; 2] && told == [true, true, !built]
            } else {
                told == [false; 3] && read.rules.is_empty()
            },
            "a table named by its folder's place says what it is: its title, what a row is, what is absent ([] when nothing \
             is) and, of a source's files, which days it covers"
        );
        ensure!(
            read.reads.values().all(|read| !read.every_version),
            "only a step reads every version of a table"
        );
        Ok(read)
    }

    fn says_a_run_of_several(&self, text: &str) -> anyhow::Result<()> {
        let said: Map<String, Value> = serde_saphyr::from_str(text)?;
        let run = said.get("run").and_then(Value::as_object);
        ensure!(
            said.len() == 1
                && run.is_some_and(|run| {
                    run.keys()
                        .all(|name| ["tables", "changes_within_hours"].contains(&name.as_str()))
                })
                && self.run.as_ref().is_some_and(|run| run.changes_within_hours.is_some()),
            "a folder whose run loads the tables of others says that run alone: the tables, and within how many hours their \
             source changes"
        );
        Ok(())
    }

    /// The columns the folder reads, `<table>.<column>` each, that `words` ([`PERSON_NAME_WORDS`]) says may name a person.
    ///
    /// # Errors
    /// `words` is not that file, or a lookup reads such a column: it is given its table's rows as they are.
    pub fn name_columns(&self, words: &str) -> anyhow::Result<BTreeSet<String>> {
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

    /// Whether it writes the table its folder's place names.
    #[must_use]
    pub fn is_placed(&self) -> bool {
        self.value.is_none() && self.table.is_empty() && !self.is_run_of_several()
    }

    /// Whether it is the run that loads the tables of other folders, and makes none of its own.
    #[must_use]
    pub fn is_run_of_several(&self) -> bool {
        self.run.as_ref().is_some_and(|run| !run.tables.is_empty())
    }

    /// The table of the folder at `place` under `datasets/`, `<layer>/<table>`.
    #[must_use]
    pub fn table_at(&self, place: &str) -> String {
        if self.is_placed() {
            place.replacen('/', ".", 1)
        } else {
            self.table.clone()
        }
    }

    /// The file of its [`stage`](Self::stage), by its path under the platform.
    #[must_use]
    pub fn stage_file(&self) -> Option<String> {
        let file =
            |stage| format!("crates/publisher/foundation-publisher-silver/src/{stage}_stage.rs");
        self.stage.as_ref().map(file)
    }

    /// Its inputs and its steps'.
    pub fn every_read(&self) -> impl Iterator<Item = &Read> {
        let of_steps = self.steps.values().flat_map(|step| step.reads.values());
        self.reads.values().chain(of_steps)
    }
}

/// How a folder's table is built.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    /// Not cut: a table no PNU keys, built in one pass (`dataset_whole`).
    Whole,
    /// By 시도: a table of the parcels, built and committed a 시도 at a time by a [`stage`](Definition::stage)
    /// (`kind_versions_stage`).
    Sido,
    /// By the Bronze object its rows are read from (`dataset_object`).
    Object,
}

/// How the rows of a table a command loads pile up (`LakehouseRowVersions`).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Versions {
    /// A load appends the rows of the keys that changed: a key's newest are its current ones.
    Latest(Latest),
    /// A load appends one whole edition.
    Edition(Edition),
    /// A row is a thing that happened: none replaces another, and every one is current.
    Events,
}

/// Which of a key's rows are current: every one of its newest version.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Latest {
    /// What orders a key's versions.
    pub newest_first: Vec<String>,
    /// The column that says `removed` of a key its source no longer has.
    pub removal: Option<String>,
    /// The columns that say nothing of the row, beside what every load writes: a row that differs in these alone is the same.
    #[serde(default)]
    pub not_content: Vec<String>,
    /// Whether a key has one row alone.
    #[serde(default)]
    pub one_row: bool,
}

/// How a table's editions are told apart and ordered.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edition {
    /// The column that names a row's edition.
    pub column: String,
    /// What orders the editions.
    pub newest_first: Vec<String>,
    /// Which of them a reader takes.
    pub read: EditionRead,
    /// What holds of a current row.
    pub current: Option<String>,
}

/// Which edition a reader takes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum EditionRead {
    /// The newest.
    Newest,
    /// The one it names.
    Pinned,
}

/// What one load brings, by the column that names it: a load whose name the table holds is not made again.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loads {
    /// An object of Bronze.
    pub object: Option<String>,
    /// A release of the source, its objects together.
    pub run: Option<String>,
    /// What stands before the object's key in the column.
    pub before: Option<String>,
    /// What parts the object's key from what follows it there.
    pub after: Option<String>,
}

/// How a write spreads a table's rows over files.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Distribution {
    /// By a digest of its partition.
    #[default]
    Hash,
    /// By ranges of its sort: a file holds one stretch of it, which a reader of a few keys finds.
    Range,
}

/// One input: a table's current rows, or the lines of a Bronze object.
///
/// Of a table, `columns` are those the SQL reads beside `pnu`, and the parcels are the served ones, by their `pnu` alone.
/// Of an object, they are the fields of a line it reads. A [`stage`](Definition::stage) says in Rust which it reads, and its
/// folder names the tables alone.
///
/// A section's SQL reads `place_id` in `pnu`'s stead, and a table whose key is the lot gives a place the rows of one
/// number. An input that names `pnu` among its columns gives those of every number the place has held,
/// each with the number its source wrote; the parcels have the one each place shows.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Read {
    /// The table it reads.
    pub table: Option<String>,
    /// The Bronze source the lines are of, by its ledger's slug: only a table cut by object reads one.
    pub bronze: Option<String>,
    /// What parts the cells of a line of the source's file.
    pub delimited: Option<String>,
    /// The file's name within the ZIP the source gives, `{region}` and `{vintage}` where each file has its own, `{sido}`
    /// where the nation's one ZIP has a file a 시도, each named by letters.
    pub member: Option<String>,
    /// Whether some of the file's values hold a line break: a line cut short is joined with those that complete it.
    #[serde(default)]
    pub joins_broken_lines: bool,
    /// The `{region}` of each file a release is made of, where they are not the code list's 시도.
    #[serde(default)]
    pub regions: Vec<String>,
    /// Those of `regions` the map does not show yet.
    #[serde(default)]
    pub pending: Vec<String>,
    /// What its collector wrote of the files it took, by its place under `control/`.
    pub control: Option<String>,
    /// Whether no row of the table is read, only which version is its newest: a change of it starts no run.
    #[serde(default)]
    pub head_only: bool,
    /// Those to show: one with a range is given empty where its value is out of it.
    #[serde(default)]
    pub columns: Vec<String>,
    /// Those read whatever their range, to ask whether two rows are of one thing.
    #[serde(default)]
    pub as_written: Vec<String>,
    /// The official name of the source it is of, by which a document says whose word a value is and as of which day: on one
    /// input of each source of a section, the one whose as-of day is the source's.
    pub source: Option<String>,
    /// How a table of no parcel (a code list) becomes the one the SQL reads.
    pub lookup: Option<LookupDefinition>,
    /// Whether the SQL reads every version the table keeps of its rows, their removals too, and not the current ones
    /// alone: only a step's, to tell what changed from one to the next.
    #[serde(default)]
    pub every_version: bool,
}

/// How a table of no parcel becomes a table of its key.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookupDefinition {
    /// Its key, by the name the parcels' rows also give it: a key whose row changed names the parcels to build again.
    pub key: String,
    /// The file of the statement that shapes it from `source`, the table's current rows.
    pub sql: String,
}

/// A table of parcels no input holds as it is: a row that lies on two parcels, or one that reaches its parcel through
/// another table. It holds a row once.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepDefinition {
    /// Each input by the name the step's SQL reads it under: the `columns` named here of a table's current rows, or of
    /// [every version](Read::every_version) of them, the whole nation's.
    pub reads: BTreeMap<String, Read>,
    /// The file of the statement that returns `pnu` and `columns`.
    pub sql: String,
    /// The columns the dataset's SQL reads of it beside `pnu`.
    pub columns: Vec<String>,
}

/// What a reader may look for in a table and not find.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Absent {
    /// What is not there.
    pub what: String,
    /// The table that has it; none when we hold it nowhere.
    pub table: Option<String>,
}

/// Which days a table tells of. The first and the last day it really holds are counted by its load.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Covers {
    /// From when.
    pub since: String,
    /// What one file of the source holds.
    pub file: FileCovers,
    /// How often the source puts one up.
    pub every: String,
}

/// What one file of a source holds.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FileCovers {
    /// The past too: the newest file tells all an older one did.
    Whole,
    /// How things stood on its day, and nothing of another.
    Day,
}

/// The columns we add to a source's, by how its files come.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Stamps {
    /// A national file a month of the building HUB, whose lot is composed from its parts.
    HubRelease,
    /// A file a 시도 of V-World, whose lot is a cell.
    VworldRelease,
}

/// How a folder is run.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    /// Within how many hours its source gives something new: the longest wait seen and the days to take it in. Of a table
    /// built from other tables, which change when they do, it is not said.
    pub changes_within_hours: Option<u32>,
    /// The task a table built from other tables is made on, where it is not [`Self::SIZE`]: a class of
    /// `config/aws-platform.contract.json` `collect.size_classes`.
    pub size: Option<String>,
    /// What its job, its command and its role go by, where it is not the table's name: a job's name is kept, for its
    /// history is under it.
    pub called: Option<String>,
    /// Whether the rows of a table computed again from others ([`Computed`](crate::Computed)) move with the day (KST) too, and
    /// not with those tables alone: each day starts it.
    #[serde(default)]
    pub each_day: bool,
    /// Whether a run keeps what it read in the work store, and one started again on the same inputs takes it from there.
    #[serde(default)]
    pub keeps: bool,
    /// The job's whole name, where a table a command loads has one from before the rule: a job's name is kept.
    pub job: Option<String>,
    /// The table whose run makes this one too: this folder is no lane.
    pub with: Option<String>,
    /// The key column a release holds one value of, and is compared within: a year's prices say nothing of another year's,
    /// nor a month's use of another month's.
    pub compared_within: Option<String>,
    /// How many letters of the key part a release into what is compared and committed at a time
    /// ([`Self::COMPARED_BY`] where it is not said).
    pub compared_by: Option<u32>,
    /// How many rows a part of the release's export has.
    pub rows_per_part: Option<u32>,
    /// Within how many metres a shape whose corners all lie is the same shape: a source draws its map anew each time.
    pub same_within_metres: Option<f64>,
    /// What the run may hold on the task's disk.
    pub disk_max: Option<String>,
    /// The collector whose whole read of its source a national rebuild waits for.
    pub after_whole: Option<String>,
    /// The tables of other folders one run loads, one after another and each by a commit of its own: this folder is that run
    /// and makes no table, and theirs say none.
    #[serde(default)]
    pub tables: IndexMap<String, TableOfRun>,
}

/// What the run of several tables does of one alone: as the same fields of [`Run`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableOfRun {
    /// What its export and its evidence go by, where it is not the table's name.
    pub called: Option<String>,
    /// How many letters of the key part its release.
    pub compared_by: Option<u32>,
}

impl Run {
    /// The task's size where none is said.
    pub const SIZE: &'static str = "medium";
    /// The letters of a key a release is parted by.
    pub const COMPARED_BY: u32 = 2;

    /// Whether it says what only the lane of a table a command loads does.
    #[must_use]
    pub const fn says_of_a_load(&self) -> bool {
        self.job.is_some()
            || self.with.is_some()
            || self.compared_by.is_some()
            || self.rows_per_part.is_some()
            || self.same_within_metres.is_some()
            || self.disk_max.is_some()
            || self.after_whole.is_some()
    }
}

/// A column of a table.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    /// Where the source's file has it.
    pub from: Option<Place>,
    /// The five columns of a second lot a line names, in the order of a lot's number: the load composes this one of them,
    /// as it does `pnu` of the line's own.
    pub lot: Option<[String; 5]>,
    /// Of a file that names no whole lot: the column of a register, `<layer>.<table>.<column>`, whose row of this value has
    /// the parcel's number. The load keeps the value as it is, and a reader joins the two.
    pub parcel_of: Option<String>,
    /// What its values are; text where it is not said.
    #[serde(rename = "type")]
    pub kind: Option<Kind>,
    /// What it is, in the source's words. A column a built table hands on under the name a table it reads has for it means
    /// what it means there.
    pub meaning: Option<String>,
    /// Whether every row of a built table holds a value in it.
    #[serde(default)]
    pub required: bool,
    /// The unit of its numbers.
    pub unit: Option<String>,
    /// Where the names of its codes are: another column, or the codes with their names.
    pub codes: Option<Value>,
    /// Whether it may hold a person's name, telephone or home address.
    #[serde(default)]
    pub personal: bool,
    /// The least and the most it can mean, null where it has no such end. A bound picked by looking at the data is none:
    /// a value that only looks too large is shown as written.
    pub range: Option<[Option<f64>; 2]>,
    /// The SQL file of the step that sets it beside what another table says of the same thing.
    pub step: Option<String>,
}

/// Where a source's file has a column.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(untagged)]
pub enum Place {
    /// The cell of a line, from 0: the file has no header.
    At(usize),
    /// The name its header gives it.
    Named(String),
    /// The name the full file's header gives it, and the daily changes'.
    Renamed([String; 2]),
}

/// What a column's values are, by the names of the lakehouse's types.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(try_from = "String")]
pub enum Kind {
    /// Text, as the source wrote it.
    String,
    /// A number with a fraction.
    Double,
    /// A whole number.
    Long,
    /// A whole number of 32 bits.
    Int,
    /// Yes or no.
    Boolean,
    /// A day.
    Date,
    /// An instant.
    Timestamp,
    /// Bytes: a shape.
    Binary,
    /// A number of this many digits, this many of them after the point.
    Decimal(u8, u8),
}

impl Kind {
    const NAMED: [(&'static str, Self); 8] = [
        ("string", Self::String),
        ("double", Self::Double),
        ("long", Self::Long),
        ("int", Self::Int),
        ("boolean", Self::Boolean),
        ("date", Self::Date),
        ("timestamp", Self::Timestamp),
        ("binary", Self::Binary),
    ];
}

impl TryFrom<String> for Kind {
    type Error = String;

    fn try_from(name: String) -> Result<Self, String> {
        let decimal = || {
            let (digits, scale) = name
                .strip_prefix("decimal(")?
                .strip_suffix(')')?
                .split_once(',')?;
            let (digits, scale) = (digits.parse().ok()?, scale.parse().ok()?);
            (1..=38)
                .contains(&digits)
                .then_some(Self::Decimal(digits, scale))
        };
        let mut named = Self::NAMED.iter();
        named
            .find(|(own, _)| *own == name)
            .map(|(_, kind)| *kind)
            .or_else(decimal)
            .ok_or_else(|| format!("{name} is no type of a column"))
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Decimal(digits, scale) = self {
            return write!(to, "decimal({digits},{scale})");
        }
        let mut named = Self::NAMED.iter();
        let name = named.find(|(_, kind)| kind == self).map(|(name, _)| *name);
        to.write_str(name.unwrap_or_default())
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
