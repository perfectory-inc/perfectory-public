//! Every folder, and what is written of them all.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use serde_json::{json, Map, Value};

use crate::{
    table::{is_plain, lane_of_several},
    Built, Computed, Definition, Loaded, Table, TableOfRun,
};

/// A dataset folder.
#[derive(Debug)]
pub struct Folder {
    /// Its path under `datasets/`.
    pub place: String,
    /// The text of its `dataset.yaml`.
    pub text: String,
    /// What that says.
    pub definition: Definition,
    /// The text of its statement; empty of a folder that has none.
    pub sql: String,
    /// Its own SQL files, the files it names and that of its stage, each by its path under the platform.
    pub files: BTreeSet<String>,
}

/// Every dataset folder of `platform`, in the order of their places.
///
/// # Errors
/// A definition is refused, or a file it names is not there.
pub fn folders(platform: &Path) -> anyhow::Result<Vec<Folder>> {
    let mut found = Vec::new();
    for group in held(&platform.join("datasets"))? {
        if !group.is_dir() {
            continue;
        }
        for folder in held(&group)? {
            let file = folder.join("dataset.yaml");
            if file.is_file() {
                let read = read_folder(platform, &folder, &file);
                found.push(read.with_context(|| folder.display().to_string())?);
            }
        }
    }
    Ok(found)
}

fn read_folder(platform: &Path, folder: &Path, file: &Path) -> anyhow::Result<Folder> {
    let text = fs::read_to_string(file)?;
    let definition = Definition::read(&text)?;
    let path = under(platform, folder)?;
    let mut files = named_files(&definition);
    files.extend(definition.stage_file());
    for file in held(folder)? {
        if file.extension().is_some_and(|kind| kind == "sql") {
            files.insert(under(platform, &file)?);
        }
    }
    for file in &files {
        ensure!(platform.join(file).is_file(), "{file} is not there");
    }
    let statement = folder.join(&definition.sql);
    let sql = if statement.is_file() {
        fs::read_to_string(statement)?
    } else {
        String::new()
    };
    let place = path
        .strip_prefix("datasets/")
        .context("a folder of datasets/")?;
    Ok(Folder {
        place: place.to_owned(),
        text,
        definition,
        sql,
        files,
    })
}

/// The files `definition` names by their paths under the platform: a name without one is of a file of the folder's own.
fn named_files(definition: &Definition) -> BTreeSet<String> {
    let of_columns = definition.columns.values().flat_map(|column| &column.step);
    let of_steps = definition.steps.values().map(|step| &step.sql);
    let lookups = definition.every_read().flat_map(|read| &read.lookup);
    let files = definition
        .functions
        .values()
        .chain(definition.contracts.values())
        .chain(of_columns)
        .chain(of_steps)
        .chain(lookups.map(|lookup| &lookup.sql))
        .chain([&definition.sql])
        .chain(&definition.removed_when)
        .chain(&definition.parcel);
    files.filter(|file| file.contains('/')).cloned().collect()
}

/// What `directory` holds, by name: the same order on every disk.
fn held(directory: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut held = fs::read_dir(directory)
        .with_context(|| directory.display().to_string())?
        .map(|entry| Ok(entry?.path()))
        .collect::<anyhow::Result<Vec<_>>>()?;
    held.sort();
    Ok(held)
}

/// `path` as the folders write it: under the platform, with `/`.
fn under(platform: &Path, path: &Path) -> anyhow::Result<String> {
    let parts = path.strip_prefix(platform)?.iter();
    let parts = parts.map(|part| part.to_str().context("a name in UTF-8"));
    Ok(parts.collect::<anyhow::Result<Vec<_>>>()?.join("/"))
}

/// The tables their folders say are born empty (`born_empty`, why, of an asset of `dataset.definition.json`).
///
/// # Errors
/// A definition cannot be read, or something other than a table says it, or gives no reason.
pub fn born_empty(platform: &Path) -> anyhow::Result<BTreeSet<String>> {
    let mut tables = BTreeSet::new();
    for group in held(&platform.join("datasets"))? {
        if !group.is_dir() {
            continue;
        }
        for folder in held(&group)? {
            let file = folder.join("dataset.definition.json");
            if file.is_file() {
                let said: Value = serde_json::from_str(&fs::read_to_string(&file)?)
                    .with_context(|| file.display().to_string())?;
                tables.extend(born_empty_of(&said)?);
            }
        }
    }
    Ok(tables)
}

fn born_empty_of(definition: &Value) -> anyhow::Result<Vec<String>> {
    let assets = definition["assets"].as_array().into_iter().flatten();
    assets
        .filter(|asset| asset.get("born_empty").is_some())
        .map(|asset| {
            let id = asset["id"].as_str().context("an asset's id")?;
            let layer = asset["type"]
                .as_str()
                .and_then(|it| it.strip_suffix("_table"));
            let name = layer.and_then(|layer| id.strip_prefix(layer)?.strip_prefix('-'));
            let (layer, name) = layer
                .zip(name)
                .with_context(|| format!("{id} is no table, so it is not born empty"))?;
            let why = asset["born_empty"].as_str().unwrap_or_default();
            ensure!(
                !why.trim().is_empty(),
                "{id} does not say why it is born empty"
            );
            Ok(format!("{layer}.{}", name.replace('-', "_")))
        })
        .collect()
}

/// What the folders say as one JSON document (`config/dataset-folders.v1.json`).
///
/// Of each folder its definition as written and the files that make it, and of each table named by its place the name, its
/// lane, and what its build or its source's load goes by.
///
/// # Errors
/// A table's folder is refused ([`Table::of`], [`Loaded::of`], [`Built::of`], [`Computed::of`]).
pub fn document(folders: &[Folder]) -> anyhow::Result<Value> {
    let (mut all, mut lanes) = (Map::new(), Map::new());
    let runs_of_several = runs_of_several(folders)?;
    for folder in folders {
        let mut said: Value = serde_saphyr::from_str(&folder.text)?;
        // What a place no column reads holds is told to who reads the folder: no program asks it.
        if let Some(said) = said.as_object_mut() {
            said.remove("unused");
        }
        let mut entry = json!({"definition": said, "files": folder.files});
        let mut source = None;
        let (table, lane, runs) = match made(folder, &runs_of_several)? {
            Some(Made::Read(table)) => {
                source = table.source();
                (table.name(), table.lane(), table.runs())
            }
            Some(Made::Loaded(table)) => {
                source = table.source();
                (table.name(), table.lane(), table.runs())
            }
            Some(Made::Built(table)) => {
                if let Some(shapes) = table.shapes(&entry["definition"]) {
                    entry["build"] = shapes;
                }
                (table.name(), Some(table.lane()), table.runs())
            }
            Some(Made::Computed(table)) => (table.name(), Some(table.lane()), table.runs()),
            None if folder.definition.is_run_of_several() => {
                let (job, lane) = lane_of_several(name_of_several(folder)?);
                let runs = json!({"job": job});
                (String::new(), Some((job, lane)), runs)
            }
            None => (String::new(), None, Value::Null),
        };
        if !table.is_empty() {
            entry["table"] = json!(table);
        }
        if let Some(source) = source {
            entry["source"] = source;
        }
        if let Some((job, lane)) = lane {
            entry["lane"] = runs;
            lanes.insert(job, lane);
        } else if folder.definition.command.is_some() {
            entry["with"] = runs;
        } else if runs_of_several.contains_key(table.as_str()) {
            entry["run_by"] = runs;
        }
        all.insert(folder.place.clone(), entry);
    }
    Ok(json!({
        "$comment": "Written from datasets/*/*/dataset.yaml by crates/lakehouse/dataset-folder; never edit. `lanes` are \
                     entries of config/aws-platform.contract.json collect.lanes.",
        "folders": all,
        "lanes": lanes,
    }))
}

/// The tables and the lanes of the folders as Rust (`lakehouse-domain/src/dataset_folders.rs`).
///
/// # Errors
/// As [`document`].
pub fn rust(folders: &[Folder], born_empty: &BTreeSet<String>) -> anyhow::Result<String> {
    let (mut constants, mut names, mut lanes) = (String::new(), String::new(), String::new());
    let (mut shapes, mut builds) = (String::new(), String::new());
    let (mut refreshes, mut computations) = (String::new(), String::new());
    let runs_of_several = runs_of_several(folders)?;
    for folder in folders {
        match made(folder, &runs_of_several)? {
            Some(Made::Loaded(table)) => {
                constants += &table.constant();
                writeln!(names, "    {},", table.constant_name())?;
                refreshes += &table.refresh_constant();
            }
            Some(Made::Read(table)) => {
                constants += &table.constant();
                writeln!(names, "    {},", table.constant_name())?;
                lanes += &table.lane_constant();
            }
            Some(Made::Built(table)) => {
                constants += &table.constant();
                writeln!(shapes, "    &{},", table.constant_name())?;
                builds += &table.build_constant();
            }
            Some(Made::Computed(table)) => {
                constants += &table.constant();
                writeln!(names, "    {},", table.constant_name())?;
                computations += &table.computation();
            }
            None => {}
        }
    }
    let mut empty = String::new();
    for table in born_empty {
        writeln!(empty, "    TableName::new({table:?}),")?;
    }
    Ok(format!(
        "//! The tables the dataset folders make, and their lanes. Written from `datasets/*/*/dataset.yaml` by\n\
         //! `crates/lakehouse/dataset-folder`; never edit.\n\n\
         use crate::{{\n    folder_lane::{{\n        built_table, column, loaded_table, vworld_release_columns, vworld_release_table, \
         FolderBuild, FolderLane, FolderRefresh,\n    }},\n    \
         hub_release::{{hub_release_columns, hub_release_table}},\n    \
         lakehouse::{{\n        ComputedCurrentTable, LakehouseCurrentRowLatest, LakehouseEditionRead, LakehouseLoadUnit, \
         LakehouseRowKey, LakehouseRowVersions,\n        LakehouseTableContract, LakehouseWriteDistribution,\n    }},\n    TableName,\n}};\n\n\
         {constants}\
         /// The Silver ones.\npub const FOLDER_TABLES: &[LakehouseTableContract] = &[\n{names}];\n\n\
         /// What a current row is of each built from other tables.\n\
         pub const FOLDER_SHAPES: &[&LakehouseTableContract] = &[\n{shapes}];\n\n\
         /// The lanes that read a source's file into one.\npub const FOLDER_LANES: &[FolderLane] = &[\n{lanes}];\n\n\
         /// The Silver refresh's lanes whose export is a command of its own.\n\
         pub const FOLDER_REFRESHES: &[FolderRefresh] = &[\n{refreshes}];\n\n\
         /// The builds of those built from other tables.\npub const FOLDER_BUILDS: &[FolderBuild] = &[\n{builds}];\n\n\
         /// The computations of those whose rows are the answer of now.\n\
         pub const COMPUTED_CURRENT_TABLES: &[ComputedCurrentTable] = &[\n{computations}];\n\n\
         /// Those born empty ([`crate::lakehouse::is_born_empty`]).\npub const BORN_EMPTY: &[TableName] = &[\n{empty}];\n"
    ))
}

/// The table a folder makes, by where its rows are from.
enum Made<'a> {
    /// A source's files, each cell of one where its folder says.
    Read(Table<'a>),
    /// A source's files, by a command of the publisher.
    Loaded(Loaded<'a>),
    /// Other tables, its rows' versions kept.
    Built(Built<'a>),
    /// Other tables, its rows replaced.
    Computed(Computed<'a>),
}

/// The run that loads each table of several, by the table: its folder's name and what it says of the table.
type RunsOfSeveral<'a> = BTreeMap<&'a str, (&'a str, &'a TableOfRun)>;

fn name_of_several(folder: &Folder) -> anyhow::Result<&str> {
    let name = folder.place.strip_prefix("silver/");
    name.filter(|name| is_plain(name)).with_context(|| {
        format!(
            "{}: the run of several tables is datasets/silver/<its name>, in words joined by _",
            folder.place
        )
    })
}

/// # Errors
/// A table is named twice, or no folder that reads a source's file makes it.
fn runs_of_several(folders: &[Folder]) -> anyhow::Result<RunsOfSeveral<'_>> {
    let of_files = folders.iter().filter(|folder| {
        let said = &folder.definition;
        said.is_placed() && said.stamps.is_some()
    });
    let of_files = of_files.map(|folder| folder.definition.table_at(&folder.place));
    let of_files = of_files.collect::<BTreeSet<_>>();
    let mut runs = RunsOfSeveral::new();
    for folder in folders
        .iter()
        .filter(|folder| folder.definition.is_run_of_several())
    {
        let name = name_of_several(folder)?;
        for (table, said) in folder.definition.run.iter().flat_map(|run| &run.tables) {
            ensure!(
                of_files.contains(table),
                "{}: {table} is no table of a source's file, each cell of one where its folder says",
                folder.place
            );
            ensure!(
                runs.insert(table, (name, said)).is_none(),
                "{}: another run loads {table} too",
                folder.place
            );
        }
    }
    Ok(runs)
}

fn made<'a>(folder: &'a Folder, runs: &RunsOfSeveral<'a>) -> anyhow::Result<Option<Made<'a>>> {
    let definition = &folder.definition;
    if !definition.is_placed() {
        return Ok(None);
    }
    let made = if Computed::is_at(&folder.place, definition) {
        Computed::of(&folder.place, definition, &folder.sql).map(Made::Computed)
    } else if definition.split.is_some() {
        Built::of(&folder.place, definition, &folder.sql).map(Made::Built)
    } else if definition.command.is_some() {
        Loaded::of(&folder.place, definition).map(Made::Loaded)
    } else {
        read_from_a_file(folder, runs).map(Made::Read)
    };
    Ok(Some(made.with_context(|| folder.place.clone())?))
}

/// # Errors
/// As [`Table::of`], or no run loads it.
fn read_from_a_file<'a>(folder: &'a Folder, runs: &RunsOfSeveral<'a>) -> anyhow::Result<Table<'a>> {
    let mut table = Table::of(&folder.place, &folder.definition)?;
    if let Some((name, said)) = runs.get(table.name().as_str()) {
        table = table.run_by(name, said)?;
    }
    ensure!(
        table.is_loaded(),
        "no run loads it: it says `run`, or the run of several tables names it"
    );
    Ok(table)
}

#[cfg(test)]
mod tests;
