//! The lanes the driver builds (`KindBuild`), one constant each, and their list (`KIND_BUILDS`).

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

/// The industrial-complex profiles: one partition, keyed by its complex (revision 2026-11-26). The
/// canonical load and the profile export read its current rows.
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

/// The names text search serves: one partition, keyed by the name. The search
/// index's sync reads its appended rows.
pub(crate) const SEARCH_NAME_BUILD: KindBuild = KindBuild {
    table: "gold.search_name",
    job: "build-search-name-versions",
    partitioning: Partitioning::Folder("national/search-names"),
};

/// The industry each registered factory reports: one partition, keyed by the factory. The factories' map file reads
/// its current rows.
pub(crate) const FACTORY_INDUSTRY_BUILD: KindBuild = KindBuild {
    table: "gold.factory_industry",
    job: "build-factory-industry-versions",
    partitioning: Partitioning::Folder("national/factory-industries"),
};

/// The parcels' marker points, of the same rows as the served parcel boundaries. It is a table and
/// a lane of its own, so building it writes nothing the boundaries' readers follow.
pub(crate) const PARCEL_MARKER_BUILD: KindBuild = KindBuild {
    table: parcel_marker_stage::TABLE.as_str(),
    job: "build-parcel-marker-versions",
    partitioning: Partitioning::Sido(&parcel_marker_stage::PARCEL_MARKERS),
};

/// Every lane the driver builds, by its command (`describe-checks` answers for them).
pub(crate) const KIND_BUILDS: [&KindBuild; 8] = [
    &REAL_TRANSACTION_BUILD,
    &BOUNDARY_SERVED_BUILD,
    &COMPLEX_CATALOG_BUILD,
    &ADMINISTRATIVE_BOUNDARY_BUILD,
    &COMPLEX_BOUNDARY_BUILD,
    &SEARCH_NAME_BUILD,
    &FACTORY_INDUSTRY_BUILD,
    &PARCEL_MARKER_BUILD,
];
