//! HUB 건축인허가 가설건축물: one row per temporary building report on a site.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 27] = hub_release_columns([
    // The SHA-256 of the row: the provider's 관리허가대장PK repeats across a permit's rows.
    "mgmt_key",
    "permit_mgmt_key",
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "whole_building_area_m2",
    "whole_floor_area_m2",
    "plot_area_m2",
    "existence_expiry_date",
    "structure_code",
    "structure_name",
    "main_purpose_code",
    "main_purpose_name",
    "building_area_m2",
    "total_floor_area_m2",
    "ground_floor_count",
]);

/// Append-only temporary-building observations, keyed by their own content. Values stay the provider's text.
///
/// A row is its own key: a monthly release appends only rows it has not held and a removal
/// marker per row it no longer holds. Repeated rows stay one key's set.
pub const SILVER_BUILDING_PERMIT_TEMPORARY_BUILDING: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_temporary_building"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
