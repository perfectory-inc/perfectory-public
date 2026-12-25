//! HUB 건축인허가 층별개요: one row per floor of a permitted building, its purpose, structure and area.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 27] = hub_release_columns([
    // 관리층별개요PK: filled and distinct on every row of the 2026-10 edition.
    "mgmt_key",
    "building_mgmt_key",
    "permit_mgmt_key",
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "structure_code",
    "structure_name",
    "main_purpose_code",
    "main_purpose_name",
    "floor_no",
    "floor_area_m2",
    "floor_kind_code",
    "floor_kind_name",
    "arch_kind_code",
    "arch_kind_name",
]);

/// Append-only floor observations of permitted buildings. Values stay the provider's text.
///
/// A monthly release appends only its changed floors and a removal marker per vanished
/// floor; a floor's version is its newest vintage's rows.
pub const SILVER_BUILDING_PERMIT_FLOOR_OVERVIEW: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_floor_overview"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
