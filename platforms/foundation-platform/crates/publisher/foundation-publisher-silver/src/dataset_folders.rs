//! The dataset folders built into the publisher, by their path under `datasets/`.
//!
//! A lane names its folder in the build registry, so a new dataset is its folder and one entry here.
//! A lane's version counts its own folder and [`crate::dataset_stage`]'s declared one
//! (`code_versions.py`), so a change to one folder builds no other again.

use std::sync::OnceLock;

use anyhow::Context;

use crate::dataset_stage::DatasetStage;

struct Folder {
    path: &'static str,
    /// Its `dataset.yaml`.
    definition: &'static str,
    /// Its SQL files, each by its name.
    sql: &'static [(&'static str, &'static str)],
    stage: OnceLock<DatasetStage>,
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
            stage: OnceLock::new(),
        }
    }
}

static FOLDERS: [Folder; 8] = [
    Folder::new(
        "by-pnu/building-permits",
        include_str!("../../../../datasets/by-pnu/building-permits/dataset.yaml"),
        &[
            (
                "document.sql",
                include_str!("../../../../datasets/by-pnu/building-permits/document.sql"),
            ),
            (
                "permits.sql",
                include_str!("../../../../datasets/by-pnu/building-permits/permits.sql"),
            ),
            (
                "regular_inspections.sql",
                include_str!(
                    "../../../../datasets/by-pnu/building-permits/regular_inspections.sql"
                ),
            ),
        ],
    ),
    Folder::new(
        "by-pnu/demolitions",
        include_str!("../../../../datasets/by-pnu/demolitions/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/by-pnu/demolitions/document.sql"),
        )],
    ),
    Folder::new(
        "by-pnu/energy",
        include_str!("../../../../datasets/by-pnu/energy/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/by-pnu/energy/document.sql"),
        )],
    ),
    Folder::new(
        "by-pnu/factories",
        include_str!("../../../../datasets/by-pnu/factories/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/by-pnu/factories/document.sql"),
        )],
    ),
    Folder::new(
        "by-pnu/ownership",
        include_str!("../../../../datasets/by-pnu/ownership/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/by-pnu/ownership/document.sql"),
        )],
    ),
    Folder::new(
        "by-pnu/parcel-land",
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
    ),
    Folder::new(
        "by-pnu/register-masters",
        include_str!("../../../../datasets/by-pnu/register-masters/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/by-pnu/register-masters/document.sql"),
        )],
    ),
    Folder::new(
        "by-pnu/sub-parcels",
        include_str!("../../../../datasets/by-pnu/sub-parcels/dataset.yaml"),
        &[
            (
                "document.sql",
                include_str!("../../../../datasets/by-pnu/sub-parcels/document.sql"),
            ),
            (
                "links.sql",
                include_str!("../../../../datasets/by-pnu/sub-parcels/links.sql"),
            ),
        ],
    ),
];

/// The stage of the dataset folder `path`, its definition read once a process.
///
/// # Errors
/// No folder is built in under `path`, or its definition is refused ([`DatasetStage::of`]).
pub fn stage(path: &str) -> anyhow::Result<&'static DatasetStage> {
    let folder = FOLDERS
        .iter()
        .find(|folder| folder.path == path)
        .with_context(|| format!("no dataset folder {path} is built into the publisher"))?;
    if let Some(read) = folder.stage.get() {
        return Ok(read);
    }
    let read = DatasetStage::of(folder.definition, folder.sql)
        .with_context(|| format!("datasets/{path}"))?;
    Ok(folder.stage.get_or_init(|| read))
}
