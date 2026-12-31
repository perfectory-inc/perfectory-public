//! HUB 철거멸실관리대장: one row per demolition or loss report, the end of a building.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 24] = hub_release_columns([
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "demolition_kind_code",
    "demolition_kind_name",
    "demolition_start_date",
    "demolition_end_date",
    "demolition_loss_date",
    "total_floor_area_m2",
    "building_count",
    "main_purpose_code",
    "main_purpose_name",
    "structure_code",
    "structure_name",
]);

/// Append-only demolition observations. Values stay the provider's text.
///
/// A parcel's rows are one version (`keep_ties`, equal rows and all), as the provider's number is empty on
/// every row: a monthly release appends every row of the parcels whose rows changed and a removal marker
/// per parcel that is gone.
pub const SILVER_BUILDING_PERMIT_DEMOLITION_LOSS: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_demolition_loss"),
    &["sigungu_cd", "bjdong_cd", "san_gubun", "bonbeon", "bubeon"],
    &["pnu"],
    &COLUMNS,
);
