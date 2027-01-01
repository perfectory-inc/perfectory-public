//! The dataset folders built into the publisher, by their path under `datasets/`.
//!
//! `build.rs` finds them, so a new dataset is its folder and the lane that names it in the build registry.
//! A lane's version counts its own folder and the declared one of the engine that builds it
//! ([`crate::dataset_stage`], [`crate::dataset_whole`]; `code_versions.py`), so a change to one
//! folder builds no other again.

use std::sync::OnceLock;

use anyhow::{bail, ensure, Context};
use dataset_folder::{Definition, Split, NAMES_A_PERSON};

use crate::{
    dataset_columns::{held_by, held_of, Tables},
    dataset_object::ObjectDataset,
    dataset_stage::DatasetStage,
    dataset_whole::WholeDataset,
    kind_versions_stage::{KindVersionsStage, ResultCheck},
    whole_table_stage::WholeTableStage,
};

/// The words a person's name is told by, and the columns a source may write one in.
const PERSON_NAME_WORDS: &str = include_str!("../../../../config/person-name-words.contract.json");

/// A folder's stage, by what its `dataset.yaml` makes of its rows.
#[derive(Debug)]
pub enum Dataset {
    /// `split: whole`.
    Whole(WholeDataset),
    /// `split: object`.
    Object(ObjectDataset),
    /// `value`: a section of a document.
    Section(DatasetStage),
}

impl Dataset {
    /// The dataset `definition` (the text of `dataset.yaml`) of the folder at `place` under `datasets/`, with its SQL
    /// `files`.
    ///
    /// # Errors
    /// Its stage refuses it, it reads a column that may name a person or has a range and nothing empties it there, or it
    /// only says what its table's columns mean.
    pub(crate) fn of(
        place: &str,
        definition: &str,
        files: &[(&str, &'static str)],
    ) -> anyhow::Result<Self> {
        let read = Definition::read(definition)?;
        let named = read.name_columns(PERSON_NAME_WORDS)?;
        ensure!(
            named.is_empty()
                || (read.split.is_none() && read.functions.contains_key(NAMES_A_PERSON)),
            "{named:?} may name a person: a section with the function {NAMES_A_PERSON} is given them empty there, and \
             no other folder reads them"
        );
        let tables = tables()?;
        ensure!(
            read.split.is_none() || read.every_read().all(|read| held_of(read, tables).is_empty()),
            "a section is given a column empty where its value is out of range, and no other folder: this one reads it \
             `as_written`"
        );
        Ok(match read.split {
            None if !read.columns.is_empty() => {
                bail!("the folder says what its table's columns are, and no stage is built of it")
            }
            None => Self::Section(DatasetStage::of(definition, files)?),
            _ if read.stage.is_some() => {
                bail!("the publisher's registry of builds lists no such stage")
            }
            Some(Split::Sido) => bail!("no SQL builds a table by 시도: a stage does"),
            Some(Split::Whole) => Self::Whole(WholeDataset::of(place, definition, files)?),
            Some(Split::Object) => Self::Object(ObjectDataset::of(definition, files)?),
        })
    }

    /// The tables its build reads.
    #[must_use]
    pub fn inputs(&self) -> Vec<&'static str> {
        match self {
            Self::Section(stage) => stage.inputs(),
            Self::Whole(stage) => stage.inputs(),
            Self::Object(_) => Vec::new(),
        }
    }

    /// Its own checks of the result.
    #[must_use]
    pub fn result_checks(&self) -> Vec<ResultCheck> {
        match self {
            Self::Section(stage) => stage.result_checks(),
            Self::Whole(stage) => stage.result_checks(),
            Self::Object(_) => Vec::new(),
        }
    }
}

struct Folder {
    path: &'static str,
    /// Its `dataset.yaml`.
    definition: &'static str,
    /// Its SQL files, each by its name, and the contract and function files it names, each by its path under the platform.
    sql: &'static [(&'static str, &'static str)],
    read: OnceLock<Dataset>,
}

impl Folder {
    const fn new(
        path: &'static str,
        definition: &'static str,
        sql: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            path,
            definition,
            sql,
            read: OnceLock::new(),
        }
    }
}

// `static FOLDERS: [Folder; N]`: every folder of `datasets/` that holds a `dataset.yaml`, listed by `build.rs`.
include!(concat!(env!("OUT_DIR"), "/dataset_folders.rs"));

/// The columns the folders give a range, read once a process.
///
/// # Errors
/// As [`held_by`].
pub(crate) fn tables() -> anyhow::Result<&'static Tables> {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    if let Some(read) = TABLES.get() {
        return Ok(read);
    }
    let read = FOLDERS
        .iter()
        .filter(|folder| {
            let mut lines = folder.definition.lines();
            lines.any(|line| line.starts_with("columns:"))
        })
        .map(|folder| {
            held_by(folder.path, folder.definition)
                .with_context(|| format!("datasets/{}", folder.path))
        })
        .collect::<anyhow::Result<_>>()?;
    Ok(TABLES.get_or_init(|| read))
}

/// The dataset folder `path`, its definition read once a process.
///
/// # Errors
/// No folder is built in under `path`, or its definition is refused ([`DatasetStage::of`], [`WholeDataset::of`],
/// [`ObjectDataset::of`]).
pub fn dataset(path: &str) -> anyhow::Result<&'static Dataset> {
    let folder = FOLDERS
        .iter()
        .find(|folder| folder.path == path)
        .with_context(|| format!("no dataset folder {path} is built into the publisher"))?;
    if let Some(read) = folder.read.get() {
        return Ok(read);
    }
    let read = Dataset::of(path, folder.definition, folder.sql)
        .with_context(|| format!("datasets/{path}"))?;
    Ok(folder.read.get_or_init(|| read))
}

/// The sections of the document `document`, each by its name: the last part of its folder's path.
///
/// # Errors
/// As [`dataset`].
pub fn sections(document: &str) -> anyhow::Result<Vec<(&'static str, &'static DatasetStage)>> {
    FOLDERS
        .iter()
        .filter_map(|folder| {
            let name = folder.path.strip_prefix(document)?.strip_prefix('/')?;
            Some((name, folder.path))
        })
        .map(|(name, path)| match dataset(path)? {
            Dataset::Section(stage) => Ok((name, stage)),
            _ => bail!("datasets/{path} is not a section"),
        })
        .collect()
}

/// The dataset folder `path`, whose rows are read from Bronze objects.
///
/// # Errors
/// As [`dataset`], or the folder reads tables.
pub fn object(path: &str) -> anyhow::Result<&'static ObjectDataset> {
    match dataset(path)? {
        Dataset::Object(stage) => Ok(stage),
        _ => bail!("datasets/{path} is not read from Bronze objects"),
    }
}
