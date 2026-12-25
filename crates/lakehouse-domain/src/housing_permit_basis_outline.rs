//! HUB 주택인허가 기본개요: one row per housing project approval, with the dates of its life.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 27] = hub_release_columns([
    "mgmt_key",
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "purpose_code",
    "purpose_name",
    "structure_code",
    "structure_name",
    "main_building_count",
    "total_floor_area_m2",
    "total_household_count",
    "approval_date",
    "start_scheduled_date",
    "start_actual_date",
    "use_inspection_scheduled_date",
    "use_inspection_date",
]);

/// Append-only housing approval observations. Values stay the provider's text: dates are `YYYYMMDD` or empty.
///
/// A monthly release appends only its changed approvals and a removal marker per vanished
/// approval; an approval's version is its newest vintage's rows.
pub const SILVER_HOUSING_PERMIT_BASIS_OUTLINE: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.housing_permit_basis_outline"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
