//! HUB 건축인허가 가설건축물: one row per temporary building report on a site.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table, PERMIT_ON_A_LOT},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 25] = hub_release_columns([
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

/// Append-only temporary-building observations. Values stay the provider's text.
///
/// A permit's rows on one parcel are one version (`keep_ties`, equal rows and all): a monthly release
/// appends every row of the ones that changed and a removal marker per one that is gone.
pub const SILVER_BUILDING_PERMIT_TEMPORARY_BUILDING: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_temporary_building"),
    PERMIT_ON_A_LOT,
    &["pnu", "permit_mgmt_key"],
    &COLUMNS,
);
