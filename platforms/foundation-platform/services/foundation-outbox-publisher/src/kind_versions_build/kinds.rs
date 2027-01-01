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

/// The served parcel boundaries: one edition as the source holds it (parcel geometry takes no
/// edits), read a 시도 at a time by its key ranges (the stage's ranged read). The tile bake's inputs are each 시도's
/// state.
pub(crate) const BOUNDARY_SERVED_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_boundary",
    job: "build-parcel-boundary-served-versions",
    partitioning: Partitioning::Sido(&SERVED_BOUNDARIES),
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

/// The served administrative boundaries: one partition,
/// keyed by the 읍면동 unit. The admin tile lane and the map-edit fold lane read its current rows.
pub(crate) const ADMINISTRATIVE_BOUNDARY_BUILD: KindBuild = KindBuild {
    table: "gold.administrative_boundary",
    job: "build-administrative-boundary-versions",
    partitioning: Partitioning::Whole(
        &administrative_boundary_served_stage::SERVED_ADMINISTRATIVE_BOUNDARIES,
    ),
};

/// The served industrial-complex boundaries: one
/// partition, keyed by the complex. The complex tile lane reads its current rows.
pub(crate) const COMPLEX_BOUNDARY_BUILD: KindBuild = KindBuild {
    table: "gold.industrial_complex_boundary",
    job: "build-industrial-complex-boundary-versions",
    partitioning: Partitioning::Whole(
        &industrial_complex_boundary_served_stage::SERVED_COMPLEX_BOUNDARIES,
    ),
};

/// The industry each registered factory reports: one partition, keyed by the factory. The factories' map file reads
/// its current rows.
pub(crate) const FACTORY_INDUSTRY_BUILD: KindBuild = KindBuild {
    table: "gold.factory_industry",
    job: "build-factory-industry-versions",
    partitioning: Partitioning::Folder("national/factory-industries"),
};

/// The lanes written here.
const KIND_BUILDS: [&KindBuild; 6] = [
    &REAL_TRANSACTION_BUILD,
    &BOUNDARY_SERVED_BUILD,
    &COMPLEX_CATALOG_BUILD,
    &ADMINISTRATIVE_BOUNDARY_BUILD,
    &COMPLEX_BOUNDARY_BUILD,
    &FACTORY_INDUSTRY_BUILD,
];

/// The stages the dataset folders name, each by its module's name less `_stage` (`dataset.yaml` `stage`).
const STAGES: [(&str, Partitioning); 1] = [(
    "parcel_marker",
    Partitioning::Sido(&parcel_marker_stage::PARCEL_MARKERS),
)];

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
