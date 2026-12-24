//! HUB 건축인허가 기본개요: one row per permit, with the dates of its life.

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
    "arch_kind_code",
    "arch_kind_name",
    "main_purpose_code",
    "main_purpose_name",
    "plot_area_m2",
    "building_area_m2",
    "total_floor_area_m2",
    "permit_date",
    "start_scheduled_date",
    "start_delayed_date",
    "start_actual_date",
    "use_approval_date",
]);

/// Append-only permit observations. Values stay the provider's text: dates are `YYYYMMDD` or empty.
///
/// A monthly release appends only its changed permits and a removal marker per vanished
/// permit; a permit's version is its newest vintage's rows.
pub const SILVER_BUILDING_PERMIT_BASIS_OUTLINE: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_basis_outline"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
