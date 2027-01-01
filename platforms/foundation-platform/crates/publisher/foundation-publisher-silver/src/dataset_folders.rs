//! The dataset folders built into the publisher, by their path under `datasets/`.
//!
//! `build.rs` finds them, so a new dataset is its folder and the lane that names it in the build registry.
//! A lane's version counts its own folder and the declared one of the engine that builds it
//! ([`crate::dataset_stage`], [`crate::dataset_whole`]; `code_versions.py`), so a change to one
//! folder builds no other again.

use std::sync::OnceLock;

use anyhow::{bail, ensure, Context};

use crate::{
    dataset_object::ObjectDataset,
    dataset_stage::{DatasetStage, Definition, Split, NAMES_A_PERSON},
    dataset_whole::WholeDataset,
    kind_versions_stage::{KindVersionsStage, ResultCheck},
    whole_table_stage::WholeTableStage,
};

/// The words a person's name is told by, and the columns a source may write one in.
const PERSON_NAME_WORDS: &str = include_str!("../../../../config/person-name-words.contract.json");

/// A folder's stage, by how its `dataset.yaml` cuts the table.
#[derive(Debug)]
pub enum Dataset {
    /// `split: sido`.
    Sido(DatasetStage),
    /// `split: whole`.
    Whole(WholeDataset),
    /// `split: object`.
    Object(ObjectDataset),
    /// `value`: a section of a document.
    Section(DatasetStage),
}

impl Dataset {
    /// The dataset `definition` (the text of `dataset.yaml`) with the folder's SQL `files`.
    ///
    /// # Errors
    /// The stage of its cut refuses it, or it reads a column that may name a person and nothing empties it there.
    pub(crate) fn of(definition: &str, files: &[(&str, &'static str)]) -> anyhow::Result<Self> {
        let read = Definition::read(definition)?;
        let named = read.name_columns(PERSON_NAME_WORDS)?;
        ensure!(
            named.is_empty()
                || (read.split == Split::Sido && read.functions.contains_key(NAMES_A_PERSON)),
            "{named:?} may name a person: a folder split by 시도, with the function {NAMES_A_PERSON}, is given them \
             empty there, and no other reads them"
        );
        Ok(match read.split {
            _ if read.value.is_some() => Self::Section(DatasetStage::of(definition, files)?),
            Split::Sido => Self::Sido(DatasetStage::of(definition, files)?),
            Split::Whole => Self::Whole(WholeDataset::of(definition, files)?),
            Split::Object => Self::Object(ObjectDataset::of(definition, files)?),
        })
    }

    /// The tables its build reads.
    #[must_use]
    pub fn inputs(&self) -> Vec<&'static str> {
        match self {
            Self::Sido(stage) | Self::Section(stage) => stage.inputs(),
            Self::Whole(stage) => stage.inputs(),
            Self::Object(_) => Vec::new(),
        }
    }

    /// Its own checks of the result.
    #[must_use]
    pub fn result_checks(&self) -> Vec<ResultCheck> {
        match self {
            Self::Sido(stage) | Self::Section(stage) => stage.result_checks(),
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
    let read =
        Dataset::of(folder.definition, folder.sql).with_context(|| format!("datasets/{path}"))?;
    Ok(folder.read.get_or_init(|| read))
}

/// The stage of the dataset folder `path`, which cuts its table by 시도.
///
/// # Errors
/// As [`dataset`], or the folder builds its table whole.
pub fn stage(path: &str) -> anyhow::Result<&'static DatasetStage> {
    match dataset(path)? {
        Dataset::Sido(stage) => Ok(stage),
        _ => bail!("datasets/{path} is not cut by 시도"),
    }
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

/// The tables that follow a list their source shows whole ([`ObjectDataset::follows_a_list`]).
///
/// # Errors
/// As [`dataset`].
pub fn listed_tables() -> anyhow::Result<Vec<&'static str>> {
    let mut tables = Vec::new();
    for folder in &FOLDERS {
        if let Dataset::Object(object) = dataset(folder.path)? {
            if object.follows_a_list() {
                tables.push(object.contract().table_name.as_str());
            }
        }
    }
    Ok(tables)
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
