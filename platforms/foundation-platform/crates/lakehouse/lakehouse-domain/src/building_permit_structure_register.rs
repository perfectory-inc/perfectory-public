//! HUB 공작물관리대장: one row per reported structure (retaining wall, chimney, tank...) on a site.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table, PERMIT_ON_A_LOT},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 30] = hub_release_columns([
    "permit_mgmt_key",
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "land_category_code",
    "land_category_name",
    "zone_code",
    "district_code",
    "precinct_code",
    "zone_name",
    "district_name",
    "precinct_name",
    "facility_kind_code",
    "facility_kind_name",
    "structure_code",
    "structure_name",
    "length",
    "height",
    "area_m2",
    "building_coverage_ratio",
]);

/// Append-only structure-ledger observations. Values stay the provider's text.
///
/// A permit's rows on one parcel are one version (`keep_ties`, equal rows and all): a monthly release
/// appends every row of the ones that changed and a removal marker per one that is gone.
pub const SILVER_BUILDING_PERMIT_STRUCTURE_REGISTER: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_structure_register"),
    PERMIT_ON_A_LOT,
    &["pnu", "permit_mgmt_key"],
    &COLUMNS,
);
