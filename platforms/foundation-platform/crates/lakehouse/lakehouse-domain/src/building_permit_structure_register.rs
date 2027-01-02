//! HUB 공작물관리대장: one row per reported structure (retaining wall, chimney, tank...) on a site.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 31] = hub_release_columns([
    // The SHA-256 of the row: the provider's 관리허가대장PK repeats across a permit's rows.
    "mgmt_key",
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

/// Append-only structure-ledger observations, keyed by their own content. Values stay the provider's text.
///
/// A row is its own key: a monthly release appends only rows it has not held and a removal
/// marker per row it no longer holds. Repeated rows stay one key's set.
pub const SILVER_BUILDING_PERMIT_STRUCTURE_REGISTER: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_structure_register"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
