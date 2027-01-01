//! The lanes the driver builds (`KindBuild`): one constant each of those written here, their list (`KIND_BUILDS`), and
//! those the dataset folders make (`kind_builds` holds both).

use std::sync::LazyLock;

#[allow(clippy::wildcard_imports)]
use super::*;

/// The 실거래 deals: a deal is placed by its address, so the stage reads its own inputs by the part that reads each
/// row.
pub(crate) const REAL_TRANSACTION_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_real_transaction",
    job: "build-parcel-real-transaction-versions",
    partitioning: Partitioning::Sido(&REAL_TRANSACTION),
};

/// Whether the run is a rehearsal: every row built, checked and compared with the head, and nothing
/// committed (no table created, no tag moved). The lane's `rehearsal` job sets it (rehearsal_lane.py).
pub(crate) const REHEARSAL_ENV: &str = "FOUNDATION_PLATFORM_GOLD_VERSIONS_REHEARSAL";

/// The industrial-complex profiles: one partition, keyed by its complex. The profile export reads its current rows.
pub(crate) const COMPLEX_CATALOG_BUILD: KindBuild = KindBuild {
    table: "gold.industrial_complex_profile",
    job: "build-complex-catalog-versions",
    partitioning: Partitioning::Folder("national/industrial-complexes"),
};

/// The industry each registered factory reports: one partition, keyed by the factory. The factories' map file reads
/// its current rows.
pub(crate) const FACTORY_INDUSTRY_BUILD: KindBuild = KindBuild {
    table: "gold.factory_industry",
    job: "build-factory-industry-versions",
    partitioning: Partitioning::Folder("national/factory-industries"),
};

/// The lanes written here.
const KIND_BUILDS: [&KindBuild; 3] = [
    &REAL_TRANSACTION_BUILD,
    &COMPLEX_CATALOG_BUILD,
    &FACTORY_INDUSTRY_BUILD,
];

/// The stages the dataset folders name, each by its module's name less `_stage` (`dataset.yaml` `stage`).
const STAGES: [(&str, Partitioning); 4] = [
    (
        "administrative_boundary_served",
        Partitioning::Whole(
            &administrative_boundary_served_stage::SERVED_ADMINISTRATIVE_BOUNDARIES,
        ),
    ),
    (
        "industrial_complex_boundary_served",
        Partitioning::Whole(&industrial_complex_boundary_served_stage::SERVED_COMPLEX_BOUNDARIES),
    ),
    (
        "parcel_boundary_served",
        Partitioning::Sido(&parcel_boundary_served_stage::SERVED_BOUNDARIES),
    ),
    (
        "parcel_marker",
        Partitioning::Sido(&parcel_marker_stage::PARCEL_MARKERS),
    ),
];

/// The lanes the dataset folders make: a folder that builds its table from other tables is one, by its SQL or by a stage.
/// One whose stage is not listed above is refused as a folder when it is opened.
static OF_FOLDERS: LazyLock<Vec<KindBuild>> = LazyLock::new(|| {
    let of = |build: &lakehouse_domain::FolderBuild| KindBuild {
        table: build.table,
        job: build.job,
        partitioning: STAGES
            .into_iter()
            .find(|(stage, _)| build.stage == Some(*stage))
            .map_or(Partitioning::Folder(build.folder), |(_, by)| by),
    };
    lakehouse_domain::FOLDER_BUILDS.iter().map(of).collect()
});

/// Every lane the driver builds, by its command (`describe-checks` answers for them).
pub(crate) fn kind_builds() -> impl Iterator<Item = &'static KindBuild> {
    KIND_BUILDS.into_iter().chain(OF_FOLDERS.iter())
}
