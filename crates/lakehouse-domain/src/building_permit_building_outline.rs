//! HUB 건축인허가 동별개요: one row per building (동) of a permit, its purpose, structure and areas.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 32] = hub_release_columns([
    // 관리동별개요PK: filled and distinct on every row of the 2026-10 edition.
    "mgmt_key",
    "permit_mgmt_key",
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "main_annex_code",
    "main_annex_name",
    "main_purpose_code",
    "main_purpose_name",
    "unit_count",
    "family_count",
    "household_count",
    "structure_code",
    "structure_name",
    "roof_code",
    "roof_name",
    "building_area_m2",
    "total_floor_area_m2",
    "far_floor_area_m2",
    "passenger_elevator_count",
    "emergency_elevator_count",
]);

/// Append-only building (동) observations of permits. Values stay the provider's text.
///
/// A monthly release appends only its changed buildings and a removal marker per vanished
/// building; a building's version is its newest vintage's rows.
pub const SILVER_BUILDING_PERMIT_BUILDING_OUTLINE: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_building_outline"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
