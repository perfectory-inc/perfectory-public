//! The dataset folders built into the publisher, by their path under `datasets/`.
//!
//! A lane names its folder in the build registry, so a new dataset is its folder and one entry here.
//! A lane's version counts its own folder and the declared one of the engine that builds it
//! ([`crate::dataset_stage`], [`crate::dataset_whole`]; `code_versions.py`), so a change to one
//! folder builds no other again.

use std::sync::OnceLock;

use anyhow::{bail, Context};

use crate::{
    dataset_object::ObjectDataset,
    dataset_stage::{DatasetStage, Definition, Split},
    dataset_whole::WholeDataset,
    kind_versions_stage::{KindVersionsStage, ResultCheck},
    whole_table_stage::WholeTableStage,
};

/// A folder's stage, by how its `dataset.yaml` cuts the table.
#[derive(Debug)]
pub enum Dataset {
    /// `split: sido`.
    Sido(DatasetStage),
    /// `split: whole`.
    Whole(WholeDataset),
    /// `split: object`.
    Object(ObjectDataset),
}

impl Dataset {
    fn of(definition: &str, files: &[(&str, &'static str)]) -> anyhow::Result<Self> {
        Ok(match Definition::read(definition)?.split {
            Split::Sido => Self::Sido(DatasetStage::of(definition, files)?),
            Split::Whole => Self::Whole(WholeDataset::of(definition, files)?),
            Split::Object => Self::Object(ObjectDataset::of(definition, files)?),
        })
    }

    /// The tables its build reads.
    #[must_use]
    pub fn inputs(&self) -> Vec<&'static str> {
        match self {
            Self::Sido(stage) => stage.inputs(),
            Self::Whole(stage) => stage.inputs(),
            Self::Object(_) => Vec::new(),
        }
    }

    /// Its own checks of the result.
    #[must_use]
    pub fn result_checks(&self) -> Vec<ResultCheck> {
        match self {
            Self::Sido(stage) => stage.result_checks(),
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

static FOLDERS: [Folder; 23] = [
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
        "by-pnu/building-profile",
        include_str!("../../../../datasets/by-pnu/building-profile/dataset.yaml"),
        &[
            (
                "document.sql",
                include_str!("../../../../datasets/by-pnu/building-profile/document.sql"),
            ),
            (
                "buildings.sql",
                include_str!("../../../../datasets/by-pnu/building-profile/buildings.sql"),
            ),
            (
                "floors.sql",
                include_str!("../../../../datasets/by-pnu/building-profile/floors.sql"),
            ),
            (
                "units.sql",
                include_str!("../../../../datasets/by-pnu/building-profile/units.sql"),
            ),
            (
                "unit_parcels.sql",
                include_str!("../../../../datasets/by-pnu/building-profile/unit_parcels.sql"),
            ),
            (
                "prices.sql",
                include_str!("../../../../datasets/by-pnu/building-profile/prices.sql"),
            ),
            (
                "datasets/functions/catalog_id.sql",
                include_str!("../../../../datasets/functions/catalog_id.sql"),
            ),
            (
                "datasets/functions/checked_register.sql",
                include_str!("../../../../datasets/functions/checked_register.sql"),
            ),
            (
                "datasets/functions/evidenced_building.sql",
                include_str!("../../../../datasets/functions/evidenced_building.sql"),
            ),
            (
                "contracts/lakehouse/building-unit-handoff.json",
                include_str!("../../../../contracts/lakehouse/building-unit-handoff.json"),
            ),
        ],
    ),
    Folder::new(
        "by-pnu/court-auction",
        include_str!("../../../../datasets/by-pnu/court-auction/dataset.yaml"),
        &[
            (
                "document.sql",
                include_str!("../../../../datasets/by-pnu/court-auction/document.sql"),
            ),
            (
                "rounds.sql",
                include_str!("../../../../datasets/by-pnu/court-auction/rounds.sql"),
            ),
            (
                "sale_results.sql",
                include_str!("../../../../datasets/by-pnu/court-auction/sale_results.sql"),
            ),
            (
                "datasets/sources/courtauction-go-kr/courtauction-go-kr.contract.json",
                include_str!("../../../../datasets/sources/courtauction-go-kr/courtauction-go-kr.contract.json"),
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
        "by-pnu/public-auction",
        include_str!("../../../../datasets/by-pnu/public-auction/dataset.yaml"),
        &[
            (
                "document.sql",
                include_str!("../../../../datasets/by-pnu/public-auction/document.sql"),
            ),
            (
                "entries.sql",
                include_str!("../../../../datasets/by-pnu/public-auction/entries.sql"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"),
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
    Folder::new(
        "by-pnu/filter-attributes",
        include_str!("../../../../datasets/by-pnu/filter-attributes/dataset.yaml"),
        &[
            (
                "document.sql",
                include_str!("../../../../datasets/by-pnu/filter-attributes/document.sql"),
            ),
            (
                "profiles.sql",
                include_str!("../../../../datasets/by-pnu/filter-attributes/profiles.sql"),
            ),
            (
                "buildings.sql",
                include_str!("../../../../datasets/by-pnu/filter-attributes/buildings.sql"),
            ),
            (
                "trades.sql",
                include_str!("../../../../datasets/by-pnu/filter-attributes/trades.sql"),
            ),
            (
                "config/land-categories.contract.json",
                include_str!("../../../../config/land-categories.contract.json"),
            ),
        ],
    ),
    Folder::new(
        "national/industrial-complexes",
        include_str!("../../../../datasets/national/industrial-complexes/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/national/industrial-complexes/document.sql"),
        )],
    ),
    Folder::new(
        "national/search-names",
        include_str!("../../../../datasets/national/search-names/dataset.yaml"),
        &[(
            "document.sql",
            include_str!("../../../../datasets/national/search-names/document.sql"),
        )],
    ),
    Folder::new(
        "by-pnu/unit-price",
        include_str!("../../../../datasets/by-pnu/unit-price/dataset.yaml"),
        &[
            (
                "document.sql",
                include_str!("../../../../datasets/by-pnu/unit-price/document.sql"),
            ),
            (
                "prices.sql",
                include_str!("../../../../datasets/by-pnu/unit-price/prices.sql"),
            ),
            (
                "datasets/functions/catalog_id.sql",
                include_str!("../../../../datasets/functions/catalog_id.sql"),
            ),
            (
                "datasets/functions/checked_register.sql",
                include_str!("../../../../datasets/functions/checked_register.sql"),
            ),
            (
                "datasets/functions/evidenced_building.sql",
                include_str!("../../../../datasets/functions/evidenced_building.sql"),
            ),
            (
                "contracts/lakehouse/building-unit-handoff.json",
                include_str!("../../../../contracts/lakehouse/building-unit-handoff.json"),
            ),
        ],
    ),
    Folder::new(
        "silver/onbid-item-detail",
        include_str!("../../../../datasets/silver/onbid-item-detail/dataset.yaml"),
        &[
            (
                "rows.sql",
                include_str!("../../../../datasets/silver/onbid-item-detail/rows.sql"),
            ),
            (
                "datasets/functions/onbid_answer.sql",
                include_str!("../../../../datasets/functions/onbid_answer.sql"),
            ),
            (
                "datasets/functions/onbid_items.sql",
                include_str!("../../../../datasets/functions/onbid_items.sql"),
            ),
            (
                "datasets/functions/onbid_whole.sql",
                include_str!("../../../../datasets/functions/onbid_whole.sql"),
            ),
            (
                "datasets/functions/onbid_json_text.sql",
                include_str!("../../../../datasets/functions/onbid_json_text.sql"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.fields.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.fields.json"),
            ),
        ],
    ),
    Folder::new(
        "silver/onbid-item-photo",
        include_str!("../../../../datasets/silver/onbid-item-photo/dataset.yaml"),
        &[
            (
                "rows.sql",
                include_str!("../../../../datasets/silver/onbid-item-photo/rows.sql"),
            ),
            (
                "datasets/functions/onbid_answer.sql",
                include_str!("../../../../datasets/functions/onbid_answer.sql"),
            ),
            (
                "datasets/functions/onbid_items.sql",
                include_str!("../../../../datasets/functions/onbid_items.sql"),
            ),
            (
                "datasets/functions/onbid_whole.sql",
                include_str!("../../../../datasets/functions/onbid_whole.sql"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"),
            ),
        ],
    ),
    Folder::new(
        "silver/onbid-item-list",
        include_str!("../../../../datasets/silver/onbid-item-list/dataset.yaml"),
        &[
            (
                "rows.sql",
                include_str!("../../../../datasets/silver/onbid-item-list/rows.sql"),
            ),
            (
                "removed_when.sql",
                include_str!("../../../../datasets/silver/onbid-item-list/removed_when.sql"),
            ),
            (
                "datasets/functions/onbid_answer.sql",
                include_str!("../../../../datasets/functions/onbid_answer.sql"),
            ),
            (
                "datasets/functions/onbid_items.sql",
                include_str!("../../../../datasets/functions/onbid_items.sql"),
            ),
            (
                "datasets/functions/onbid_whole.sql",
                include_str!("../../../../datasets/functions/onbid_whole.sql"),
            ),
            (
                "datasets/functions/onbid_decimal.sql",
                include_str!("../../../../datasets/functions/onbid_decimal.sql"),
            ),
            (
                "datasets/functions/onbid_kst.sql",
                include_str!("../../../../datasets/functions/onbid_kst.sql"),
            ),
            (
                "datasets/functions/onbid_pnu.sql",
                include_str!("../../../../datasets/functions/onbid_pnu.sql"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"),
            ),
        ],
    ),
    Folder::new(
        "silver/onbid-item-bid-result",
        include_str!("../../../../datasets/silver/onbid-item-bid-result/dataset.yaml"),
        &[
            (
                "rows.sql",
                include_str!("../../../../datasets/silver/onbid-item-bid-result/rows.sql"),
            ),
            (
                "datasets/functions/onbid_answer.sql",
                include_str!("../../../../datasets/functions/onbid_answer.sql"),
            ),
            (
                "datasets/functions/onbid_items.sql",
                include_str!("../../../../datasets/functions/onbid_items.sql"),
            ),
            (
                "datasets/functions/onbid_whole.sql",
                include_str!("../../../../datasets/functions/onbid_whole.sql"),
            ),
            (
                "datasets/functions/onbid_decimal.sql",
                include_str!("../../../../datasets/functions/onbid_decimal.sql"),
            ),
            (
                "datasets/functions/onbid_kst.sql",
                include_str!("../../../../datasets/functions/onbid_kst.sql"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"),
            ),
        ],
    ),
    Folder::new(
        "silver/onbid-announcement",
        include_str!("../../../../datasets/silver/onbid-announcement/dataset.yaml"),
        &[
            (
                "rows.sql",
                include_str!("../../../../datasets/silver/onbid-announcement/rows.sql"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"),
            ),
            (
                "datasets/functions/onbid_answer.sql",
                include_str!("../../../../datasets/functions/onbid_answer.sql"),
            ),
            (
                "datasets/functions/onbid_items.sql",
                include_str!("../../../../datasets/functions/onbid_items.sql"),
            ),
            (
                "datasets/functions/onbid_whole.sql",
                include_str!("../../../../datasets/functions/onbid_whole.sql"),
            ),
            (
                "datasets/functions/onbid_kst.sql",
                include_str!("../../../../datasets/functions/onbid_kst.sql"),
            ),
        ],
    ),
    Folder::new(
        "silver/onbid-announcement-bid-result",
        include_str!("../../../../datasets/silver/onbid-announcement-bid-result/dataset.yaml"),
        &[
            (
                "rows.sql",
                include_str!("../../../../datasets/silver/onbid-announcement-bid-result/rows.sql"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"),
            ),
            (
                "datasets/functions/onbid_answer.sql",
                include_str!("../../../../datasets/functions/onbid_answer.sql"),
            ),
            (
                "datasets/functions/onbid_items.sql",
                include_str!("../../../../datasets/functions/onbid_items.sql"),
            ),
            (
                "datasets/functions/onbid_whole.sql",
                include_str!("../../../../datasets/functions/onbid_whole.sql"),
            ),
            (
                "datasets/functions/onbid_kst.sql",
                include_str!("../../../../datasets/functions/onbid_kst.sql"),
            ),
        ],
    ),
    Folder::new(
        "silver/onbid-announcement-detail",
        include_str!("../../../../datasets/silver/onbid-announcement-detail/dataset.yaml"),
        &[
            (
                "rows.sql",
                include_str!("../../../../datasets/silver/onbid-announcement-detail/rows.sql"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"),
            ),
            (
                "datasets/functions/onbid_answer.sql",
                include_str!("../../../../datasets/functions/onbid_answer.sql"),
            ),
            (
                "datasets/functions/onbid_items.sql",
                include_str!("../../../../datasets/functions/onbid_items.sql"),
            ),
            (
                "datasets/functions/onbid_whole.sql",
                include_str!("../../../../datasets/functions/onbid_whole.sql"),
            ),
            (
                "datasets/functions/onbid_json_text.sql",
                include_str!("../../../../datasets/functions/onbid_json_text.sql"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.fields.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.fields.json"),
            ),
        ],
    ),
    Folder::new(
        "silver/onbid-item-bid-info",
        include_str!("../../../../datasets/silver/onbid-item-bid-info/dataset.yaml"),
        &[
            (
                "rows.sql",
                include_str!("../../../../datasets/silver/onbid-item-bid-info/rows.sql"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"),
            ),
            (
                "datasets/functions/onbid_answer.sql",
                include_str!("../../../../datasets/functions/onbid_answer.sql"),
            ),
            (
                "datasets/functions/onbid_items.sql",
                include_str!("../../../../datasets/functions/onbid_items.sql"),
            ),
            (
                "datasets/functions/onbid_whole.sql",
                include_str!("../../../../datasets/functions/onbid_whole.sql"),
            ),
            (
                "datasets/functions/onbid_decimal.sql",
                include_str!("../../../../datasets/functions/onbid_decimal.sql"),
            ),
            (
                "datasets/functions/onbid_json_text.sql",
                include_str!("../../../../datasets/functions/onbid_json_text.sql"),
            ),
            (
                "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.fields.json",
                include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.fields.json"),
            ),
        ],
    ),
];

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
