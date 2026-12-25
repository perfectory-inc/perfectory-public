//! HUB 철거멸실관리대장: one row per demolition or loss report, the end of a building.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 26] = hub_release_columns([
    // The SHA-256 of the row: the provider's 관리번호 column is empty on every row.
    "mgmt_key",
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

/// Append-only demolition observations, keyed by their own content. Values stay the provider's text.
///
/// A row is its own key: a monthly release appends only rows it has not held and a removal
/// marker per row it no longer holds. Repeated rows stay one key's set.
pub const SILVER_BUILDING_PERMIT_DEMOLITION_LOSS: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_demolition_loss"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
