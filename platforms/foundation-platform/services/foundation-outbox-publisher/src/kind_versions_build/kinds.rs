//! The lanes the driver builds (`KindBuild`), one constant each, and their list (`KIND_BUILDS`).

#[allow(clippy::wildcard_imports)]
use super::*;

/// Lane 1: the 총괄표제부.
pub(crate) const REGISTER_MASTERS_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_register_master",
    job: "build-parcel-register-masters-versions",
    partitioning: Partitioning::Folder("by-pnu/register-masters"),
};

/// Lane 2: the 철거·멸실 reports.
pub(crate) const DEMOLITIONS_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_demolition",
    job: "build-parcel-demolitions-versions",
    partitioning: Partitioning::Folder("by-pnu/demolitions"),
};

/// Lane 3: the building energy.
pub(crate) const ENERGY_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_energy_use",
    job: "build-parcel-energy-versions",
    partitioning: Partitioning::Folder("by-pnu/energy"),
};

/// Lane 4: the 부속지번, read from both of a link's parcels.
pub(crate) const SUB_PARCELS_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_sub_parcel",
    job: "build-parcel-sub-parcels-versions",
    partitioning: Partitioning::Folder("by-pnu/sub-parcels"),
};

/// Lane 5: the 건축인허가 and the other files of the permit family.
pub(crate) const BUILDING_PERMITS_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_building_permit",
    job: "build-parcel-building-permits-versions",
    partitioning: Partitioning::Folder("by-pnu/building-permits"),
};

/// The parcel profile: the land facts of each parcel.
pub(crate) const PARCEL_PANEL_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_profile",
    job: "build-parcel-panel-versions",
    partitioning: Partitioning::Folder("by-pnu/parcel-land"),
};

/// The building profile: the buildings of each parcel, by their registers.
pub(crate) const BUILDING_PROFILE_BUILD: KindBuild = KindBuild {
    table: "gold.building_profile",
    job: "build-building-profile-versions",
    partitioning: Partitioning::FolderAtOnce("by-pnu/building-profile"),
};

/// Lane 6: the owners.
pub(crate) const OWNERSHIP_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_ownership",
    job: "build-parcel-ownership-versions",
    partitioning: Partitioning::Folder("by-pnu/ownership"),
};

/// Lane 7: the registered factories.
pub(crate) const FACTORIES_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_factory",
    job: "build-parcel-factories-versions",
    partitioning: Partitioning::Folder("by-pnu/factories"),
};

/// Lane 8: the 공매 rounds.
pub(crate) const PUBLIC_AUCTION_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_public_auction",
    job: "build-parcel-public-auction-versions",
    partitioning: Partitioning::FolderAtOnce("by-pnu/public-auction"),
};

/// Lane 9: the 실거래 deals: a deal is placed by its address, so the stage
/// reads its own inputs by the part that reads each row. A 시도 is its own
/// commit: the first build is longer than one run of its unit, and the table keeps the 시도 a run
/// committed.
pub(crate) const REAL_TRANSACTION_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_real_transaction",
    job: "build-parcel-real-transaction-versions",
    partitioning: Partitioning::Sido {
        stage: &REAL_TRANSACTION,
        per_sido_commits: true,
    },
};

/// The served parcel boundaries: one edition as the source holds it (parcel geometry takes no
/// edits), read a 시도 at a time by its key ranges (the stage's ranged read). A 시도 is its own
/// commit: the tile bake's inputs are each 시도's state.
pub(crate) const BOUNDARY_SERVED_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_boundary",
    job: "build-parcel-boundary-served-versions",
    partitioning: Partitioning::Sido {
        stage: &SERVED_BOUNDARIES,
        per_sido_commits: true,
    },
};

/// Whether the run is a rehearsal: every row built, checked and compared with the head, and nothing
/// committed (no table created, no tag moved). The lane's `rehearsal` job sets it (rehearsal_lane.py).
pub(crate) const REHEARSAL_ENV: &str = "FOUNDATION_PLATFORM_GOLD_VERSIONS_REHEARSAL";

/// The unit official prices, the registers pinned to the building profile's build (`host_pins`).
pub(crate) const UNIT_PRICE_BUILD: KindBuild = KindBuild {
    table: "gold.unit_official_price",
    job: "build-unit-price-versions",
    partitioning: Partitioning::FolderAtOnce("by-pnu/unit-price"),
};

/// Lane 9: the 경매 items in progress and sale results.
pub(crate) const COURT_AUCTION_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_court_auction",
    job: "build-parcel-court-auction-versions",
    partitioning: Partitioning::FolderAtOnce("by-pnu/court-auction"),
};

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
    partitioning: Partitioning::Whole {
        stage: &administrative_boundary_served_stage::SERVED_ADMINISTRATIVE_BOUNDARIES,
    },
};

/// The served industrial-complex boundaries: one
/// partition, keyed by the complex. The complex tile lane reads its current rows.
pub(crate) const COMPLEX_BOUNDARY_BUILD: KindBuild = KindBuild {
    table: "gold.industrial_complex_boundary",
    job: "build-industrial-complex-boundary-versions",
    partitioning: Partitioning::Whole {
        stage: &industrial_complex_boundary_served_stage::SERVED_COMPLEX_BOUNDARIES,
    },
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
    partitioning: Partitioning::Sido {
        stage: &parcel_marker_stage::PARCEL_MARKERS,
        per_sido_commits: true,
    },
};

/// Every lane the driver builds, by its command (`describe-checks` answers for them).
pub(crate) const KIND_BUILDS: [&KindBuild; 20] = [
    &REGISTER_MASTERS_BUILD,
    &DEMOLITIONS_BUILD,
    &ENERGY_BUILD,
    &SUB_PARCELS_BUILD,
    &BUILDING_PERMITS_BUILD,
    &PARCEL_PANEL_BUILD,
    &BUILDING_PROFILE_BUILD,
    &OWNERSHIP_BUILD,
    &FACTORIES_BUILD,
    &PUBLIC_AUCTION_BUILD,
    &REAL_TRANSACTION_BUILD,
    &BOUNDARY_SERVED_BUILD,
    &UNIT_PRICE_BUILD,
    &COURT_AUCTION_BUILD,
    &COMPLEX_CATALOG_BUILD,
    &ADMINISTRATIVE_BOUNDARY_BUILD,
    &COMPLEX_BOUNDARY_BUILD,
    &SEARCH_NAME_BUILD,
    &FACTORY_INDUSTRY_BUILD,
    &PARCEL_MARKER_BUILD,
];
