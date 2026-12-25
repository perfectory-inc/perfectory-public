//! HUB 건축인허가 대수선: one row per repaired structural part of a permit.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 20] = hub_release_columns([
    // The SHA-256 of the row: the provider's 관리허가대장PK repeats across a permit's rows.
    "mgmt_key",
    "permit_mgmt_key",
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "major_repair_kind_code",
    "major_repair_kind_name",
    "major_repair_change_code",
    "major_repair_change_name",
]);

/// Append-only major-repair observations, keyed by their own content. Values stay the provider's text.
///
/// A row is its own key: a monthly release appends only rows it has not held and a removal
/// marker per row it no longer holds. Repeated rows stay one key's set.
pub const SILVER_BUILDING_PERMIT_MAJOR_REPAIR: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_major_repair"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
