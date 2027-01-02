//! HUB 총괄표제부: one row per site of several buildings, with the site totals.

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
    "plot_area_m2",
    "building_area_m2",
    "total_floor_area_m2",
    "building_coverage_ratio",
    "floor_area_ratio",
    "main_purpose_code",
    "main_purpose_name",
    "main_building_count",
    "annex_building_count",
    "parking_count",
    "permit_date",
    "start_date",
    "use_approval_date",
]);

/// Append-only site observations. Values stay the provider's text: dates are `YYYYMMDD` or empty.
///
/// A monthly release appends only its changed sites and a removal marker per vanished
/// site; a site's version is its newest vintage's rows.
pub const SILVER_BUILDING_REGISTER_RECAP_TITLE: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_register_recap_title"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
