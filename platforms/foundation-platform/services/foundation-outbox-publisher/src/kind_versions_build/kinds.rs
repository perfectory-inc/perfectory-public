//! The lanes the driver builds (`KindBuild`), one constant each, and their list (`KIND_BUILDS`).

#[allow(clippy::wildcard_imports)]
use super::*;

/// Lane 1: the 총괄표제부.
pub(crate) const REGISTER_MASTERS_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_register_master",
    lane: Serves::ByPnuLane("parcel-register-masters"),
    replaced: "gold.parcel_register_masters",
    job: "build-parcel-register-masters-versions",
    partitioning: Partitioning::Sido {
        stage: &REGISTER_MASTERS,
        per_sido_commits: true,
    },
};

/// Lane 2: the 철거·멸실 reports.
pub(crate) const DEMOLITIONS_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_demolition",
    lane: Serves::ByPnuLane("parcel-demolitions"),
    replaced: "gold.parcel_demolitions",
    job: "build-parcel-demolitions-versions",
    partitioning: Partitioning::Sido {
        stage: &DEMOLITIONS,
        per_sido_commits: true,
    },
};

/// Lane 3: the building energy.
pub(crate) const ENERGY_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_energy_use",
    lane: Serves::ByPnuLane("parcel-energy"),
    replaced: "gold.parcel_energy",
    job: "build-parcel-energy-versions",
    partitioning: Partitioning::Sido {
        stage: &ENERGY,
        per_sido_commits: true,
    },
};

/// Lane 4: the 부속지번, read from both of a link's parcels.
pub(crate) const SUB_PARCELS_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_sub_parcel",
    lane: Serves::ByPnuLane("parcel-sub-parcels"),
    replaced: "gold.parcel_sub_parcels",
    job: "build-parcel-sub-parcels-versions",
    partitioning: Partitioning::Sido {
        stage: &SUB_PARCELS,
        per_sido_commits: true,
    },
};

/// Lane 5: the 건축인허가 and the other files of the permit family.
pub(crate) const BUILDING_PERMITS_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_building_permit",
    lane: Serves::ByPnuLane("parcel-building-permits"),
    replaced: "gold.parcel_building_permits",
    job: "build-parcel-building-permits-versions",
    partitioning: Partitioning::Sido {
        stage: &BUILDING_PERMITS,
        per_sido_commits: true,
    },
};

/// The parcel panel's versions table, the parcel profile:
/// built on AWS from its inputs' heads since B5 of the Basin move.
/// Its readers read it (`Serves::Table`), so no run is a shadow; the host lane's bake still names
/// the Spark `gold.parcel_panel` left in Basin until it moves.
pub(crate) const PARCEL_PANEL_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_profile",
    lane: Serves::Table("gold.parcel_profile"),
    replaced: "gold.parcel_panel",
    job: "build-parcel-panel-versions",
    partitioning: Partitioning::Sido {
        stage: &PANEL,
        per_sido_commits: true,
    },
};

/// The building panel's versions table, the building profile:
/// the parcel profile's shape (B5 of the Basin move, W136), built on AWS from its inputs' heads.
/// Its readers read it (`Serves::Table`), so no run is a shadow; the building lane's bake still
/// names the Spark `gold.building_panel` left in Basin until it moves (W129), and the verdict is the
/// T17 compare of one 시도 against it.
pub(crate) const BUILDING_PROFILE_BUILD: KindBuild = KindBuild {
    table: "gold.building_profile",
    lane: Serves::Table("gold.building_profile"),
    replaced: "gold.building_panel",
    job: "build-building-profile-versions",
    partitioning: Partitioning::Sido {
        stage: &BUILDING_PROFILE,
        per_sido_commits: false,
    },
};

/// Lane 6: the owners.
pub(crate) const OWNERSHIP_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_ownership",
    lane: Serves::ByPnuLane("parcel-ownership"),
    replaced: "gold.parcel_ownership",
    job: "build-parcel-ownership-versions",
    partitioning: Partitioning::Sido {
        stage: &OWNERSHIP,
        per_sido_commits: true,
    },
};

/// The 용도지역 kind, a land section of the parcel profile built by its one copy
/// (`land_section_stage`).
pub(crate) const ZONING_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_zoning",
    lane: Serves::ByPnuLane("parcel-zoning"),
    replaced: "gold.parcel_zoning",
    job: "build-parcel-zoning-versions",
    partitioning: Partitioning::Sido {
        stage: &LAND_ZONING,
        per_sido_commits: true,
    },
};

/// The 공시지가 kind, a land section of the parcel profile built by its one copy
/// (`land_section_stage`).
pub(crate) const PRICE_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_price",
    lane: Serves::ByPnuLane("parcel-price"),
    replaced: "gold.parcel_price",
    job: "build-parcel-price-versions",
    partitioning: Partitioning::Sido {
        stage: &LAND_PRICE,
        per_sido_commits: true,
    },
};

/// The 토지특성 kind, a land section of the parcel profile built by its one copy
/// (`land_section_stage`).
pub(crate) const CHARACTERISTICS_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_characteristic",
    lane: Serves::ByPnuLane("parcel-characteristics"),
    replaced: "gold.parcel_characteristics",
    job: "build-parcel-characteristics-versions",
    partitioning: Partitioning::Sido {
        stage: &LAND_CHARACTERISTICS,
        per_sido_commits: true,
    },
};

/// The 임야대장 kind, a land section of the parcel profile built by its one copy
/// (`land_section_stage`).
pub(crate) const FOREST_LEDGER_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_forest_ledger",
    lane: Serves::ByPnuLane("parcel-forest-ledger"),
    replaced: "gold.parcel_forest_ledger",
    job: "build-parcel-forest-ledger-versions",
    partitioning: Partitioning::Sido {
        stage: &LAND_FOREST_LEDGER,
        per_sido_commits: true,
    },
};

/// The 토지이동이력 kind, a land section of the parcel profile built by its one copy
/// (`land_section_stage`).
pub(crate) const TRANSFER_HISTORY_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_transfer_history",
    lane: Serves::ByPnuLane("parcel-transfer-history"),
    replaced: "gold.parcel_transfer_history",
    job: "build-parcel-transfer-history-versions",
    partitioning: Partitioning::Sido {
        stage: &LAND_TRANSFER_HISTORY,
        per_sido_commits: true,
    },
};

/// The 대지권 kind, a land section of the parcel profile built by its one copy
/// (`land_section_stage`).
pub(crate) const LAND_RIGHTS_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_land_right",
    lane: Serves::ByPnuLane("parcel-land-rights"),
    replaced: "gold.parcel_land_rights",
    job: "build-parcel-land-rights-versions",
    partitioning: Partitioning::Sido {
        stage: &LAND_RIGHTS,
        per_sido_commits: true,
    },
};

/// The regulation zones, a kind with its own producer built from the zone polygons
/// (`regulation_zone_stage`).
pub(crate) const REGULATION_ZONES_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_regulation_zone",
    lane: Serves::ByPnuLane("parcel-regulation-zones"),
    replaced: "gold.parcel_regulation_zones",
    job: "build-parcel-regulation-zones-versions",
    partitioning: Partitioning::Sido {
        stage: &REGULATION_ZONES,
        per_sido_commits: true,
    },
};

/// Lane 7: the registered factories.
pub(crate) const FACTORIES_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_factory",
    lane: Serves::ByPnuLane("parcel-factories"),
    replaced: "gold.parcel_factories",
    job: "build-parcel-factories-versions",
    partitioning: Partitioning::Sido {
        stage: &FACTORIES,
        per_sido_commits: true,
    },
};

/// Lane 8: the 공매 rounds, built as of an instant.
pub(crate) const PUBLIC_AUCTION_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_public_auction",
    lane: Serves::ByPnuLane("parcel-public-auction"),
    replaced: "gold.parcel_public_auction",
    job: "build-parcel-public-auction-versions",
    partitioning: Partitioning::Sido {
        stage: &PUBLIC_AUCTION,
        per_sido_commits: false,
    },
};

/// Lane 9: the 실거래 deals: a deal is placed by its address, so the stage
/// reads its own inputs by the part that reads each row. A 시도 is its own
/// commit: the first build is longer than one run of its unit, and the table keeps the 시도 a run
/// committed.
pub(crate) const REAL_TRANSACTION_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_real_transaction",
    lane: Serves::ByPnuLane("parcel-real-transaction"),
    replaced: "gold.parcel_real_transaction",
    job: "build-parcel-real-transaction-versions",
    partitioning: Partitioning::Sido {
        stage: &REAL_TRANSACTION,
        per_sido_commits: true,
    },
};

/// The 호 공시가격: the price table's current rows, every commit recording
/// the newest vintage's composition among them (the stage's `batch_input`), the registers pinned to the building Gold's build once the lane is no shadow
/// (`pins_from`), and a build that shrinks the price histories of more of the current units than
/// the contract allows refused before anything is appended (`national_checks`). Committed whole: that
/// check judges every 시도 together.
/// The parcel nearby kind: the nearest facilities, the store count and the highway
/// list of each served parcel. A commit that only the stores moved records why (the stage's
/// `change_explanation`). Committed whole: the explanation judges every 시도's diff.
pub(crate) const NEARBY_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_nearby_facility",
    lane: Serves::ByPnuLane("parcel-nearby"),
    replaced: "gold.parcel_nearby",
    job: "build-parcel-nearby-versions",
    partitioning: Partitioning::Sido {
        stage: &NEARBY,
        per_sido_commits: false,
    },
};

/// The served parcel boundaries: one edition as the source holds it (parcel geometry takes no
/// edits), read a 시도 at a time by its key ranges (the stage's ranged read). A 시도 is its own
/// commit: the tile bake's inputs are each 시도's state. The tile bake reads this table: the build
/// is no shadow.
pub(crate) const BOUNDARY_SERVED_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_boundary",
    lane: Serves::Table("gold.parcel_boundary"),
    replaced: lakehouse_domain::lakehouse::GOLD_PARCEL_BOUNDARY_SERVED
        .table_name
        .as_str(),
    job: "build-parcel-boundary-served-versions",
    partitioning: Partitioning::Sido {
        stage: &SERVED_BOUNDARIES,
        per_sido_commits: true,
    },
};

/// Whether the run is a rehearsal: every row built, checked and compared with the head, and nothing
/// committed (no table created, no tag moved). The lane's `rehearsal` job sets it (rehearsal_lane.py).
pub(crate) const REHEARSAL_ENV: &str = "FOUNDATION_PLATFORM_GOLD_VERSIONS_REHEARSAL";

/// The unit price Gold's versions table, the unit official price: built on AWS from its inputs' heads since B5 of the Basin move, the
/// registers pinned to the building profile's build (`host_pins`). Its readers read it
/// (`Serves::Table`), so no run is a shadow; the unit-price lane's bake still names the Spark
/// `gold.unit_price` left in Basin until it moves with the building lane it follows (W129), and
/// the verdict is the T17 compare of one 시도 against it.
pub(crate) const UNIT_PRICE_BUILD: KindBuild = KindBuild {
    table: "gold.unit_official_price",
    lane: Serves::Table("gold.unit_official_price"),
    replaced: "gold.unit_price",
    job: "build-unit-price-versions",
    partitioning: Partitioning::Sido {
        stage: &UNIT_PRICE,
        per_sido_commits: false,
    },
};

/// Lane 9: the 경매 items in progress and sale results, built as
/// of an instant.
pub(crate) const COURT_AUCTION_BUILD: KindBuild = KindBuild {
    table: "gold.parcel_court_auction",
    lane: Serves::ByPnuLane("parcel-court-auction"),
    replaced: "gold.parcel_court_auction",
    job: "build-parcel-court-auction-versions",
    partitioning: Partitioning::Sido {
        stage: &COURT_AUCTION,
        per_sido_commits: false,
    },
};

/// The industrial-complex catalog: one partition, keyed by its complex (revision 2026-11-26). Its
/// readers (the canonical load and the profile export) read this table's current rows since the
/// takeover: the build is no shadow.
pub(crate) const COMPLEX_CATALOG_BUILD: KindBuild = KindBuild {
    table: "gold.industrial_complex_profile",
    lane: Serves::Table("gold.industrial_complex_profile"),
    replaced: complex_catalog_stage::REPLACED.as_str(),
    job: "build-complex-catalog-versions",
    partitioning: Partitioning::Whole {
        stage: &complex_catalog_stage::CATALOG,
        sido_column: Some("sido_code"),
    },
};

/// The served administrative boundaries: one partition,
/// keyed by the 읍면동 unit. The admin tile lane and the map-edit fold lane read its current rows:
/// the build is no shadow, and the Spark served Gold it replaces stayed in Basin.
pub(crate) const ADMINISTRATIVE_BOUNDARY_BUILD: KindBuild = KindBuild {
    table: "gold.administrative_boundary",
    lane: Serves::Table("gold.administrative_boundary"),
    replaced: administrative_boundary_served_stage::REPLACED.as_str(),
    job: "build-administrative-boundary-versions",
    partitioning: Partitioning::Whole {
        stage: &administrative_boundary_served_stage::SERVED_ADMINISTRATIVE_BOUNDARIES,
        sido_column: Some("canonical_code"),
    },
};

/// The served industrial-complex boundaries: one
/// partition, keyed by the complex. The complex tile lane reads its current rows.
pub(crate) const COMPLEX_BOUNDARY_BUILD: KindBuild = KindBuild {
    table: "gold.industrial_complex_boundary",
    lane: Serves::Table("gold.industrial_complex_boundary"),
    replaced: industrial_complex_boundary_served_stage::REPLACED.as_str(),
    job: "build-industrial-complex-boundary-versions",
    partitioning: Partitioning::Whole {
        stage: &industrial_complex_boundary_served_stage::SERVED_COMPLEX_BOUNDARIES,
        sido_column: None,
    },
};

/// The names text search serves: one partition, keyed by the name. The search
/// index's sync reads its appended rows; nothing is replaced, so no takeover compares it.
pub(crate) const SEARCH_NAME_BUILD: KindBuild = KindBuild {
    table: search_name_stage::TABLE.as_str(),
    lane: Serves::Table(search_name_stage::TABLE.as_str()),
    replaced: search_name_stage::TABLE.as_str(),
    job: "build-search-name-versions",
    partitioning: Partitioning::Whole {
        stage: &search_name_stage::SEARCH_NAMES,
        sido_column: Some("sido"),
    },
};

/// The places' filter attributes the place list and count read, keyed and cut
/// by the parcel; nothing is replaced, so no takeover compares it.
pub(crate) const PLACE_FILTER_ATTRIBUTE_BUILD: KindBuild = KindBuild {
    table: place_filter_attribute_stage::TABLE.as_str(),
    lane: Serves::Table(place_filter_attribute_stage::TABLE.as_str()),
    replaced: place_filter_attribute_stage::TABLE.as_str(),
    job: "build-place-filter-attribute-versions",
    partitioning: Partitioning::Sido {
        stage: &place_filter_attribute_stage::PLACE_FILTER_ATTRIBUTES,
        per_sido_commits: true,
    },
};

/// The parcels' marker points, of the same rows as the served parcel boundaries. It is a table and
/// a lane of its own, so building it writes nothing the boundaries' readers follow.
pub(crate) const PARCEL_MARKER_BUILD: KindBuild = KindBuild {
    table: parcel_marker_stage::TABLE.as_str(),
    lane: Serves::Table(parcel_marker_stage::TABLE.as_str()),
    replaced: parcel_marker_stage::TABLE.as_str(),
    job: "build-parcel-marker-versions",
    partitioning: Partitioning::Sido {
        stage: &parcel_marker_stage::PARCEL_MARKERS,
        per_sido_commits: true,
    },
};

/// Every lane the driver builds, by its command (`describe-checks` answers for them).
pub(crate) const KIND_BUILDS: [&KindBuild; 28] = [
    &REGISTER_MASTERS_BUILD,
    &DEMOLITIONS_BUILD,
    &ENERGY_BUILD,
    &SUB_PARCELS_BUILD,
    &BUILDING_PERMITS_BUILD,
    &PARCEL_PANEL_BUILD,
    &BUILDING_PROFILE_BUILD,
    &OWNERSHIP_BUILD,
    &ZONING_BUILD,
    &PRICE_BUILD,
    &CHARACTERISTICS_BUILD,
    &FOREST_LEDGER_BUILD,
    &TRANSFER_HISTORY_BUILD,
    &LAND_RIGHTS_BUILD,
    &REGULATION_ZONES_BUILD,
    &FACTORIES_BUILD,
    &PUBLIC_AUCTION_BUILD,
    &REAL_TRANSACTION_BUILD,
    &NEARBY_BUILD,
    &BOUNDARY_SERVED_BUILD,
    &UNIT_PRICE_BUILD,
    &COURT_AUCTION_BUILD,
    &COMPLEX_CATALOG_BUILD,
    &ADMINISTRATIVE_BOUNDARY_BUILD,
    &COMPLEX_BOUNDARY_BUILD,
    &SEARCH_NAME_BUILD,
    &PLACE_FILTER_ATTRIBUTE_BUILD,
    &PARCEL_MARKER_BUILD,
];
