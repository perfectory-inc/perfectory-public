//! HUB 건축인허가 주차장: one row per permit, its parking spaces by kind.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 21] = hub_release_columns([
    "mgmt_key",
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "indoor_self_parking_count",
    "indoor_self_parking_area_m2",
    "outdoor_self_parking_count",
    "outdoor_self_parking_area_m2",
    "indoor_mechanical_parking_count",
    "indoor_mechanical_parking_area_m2",
]);

/// Append-only permit parking observations, keyed by 관리허가대장PK. Values stay the provider's text.
///
/// A monthly release appends only the permits whose row changed and a removal marker per permit
/// it no longer holds.
pub const SILVER_BUILDING_PERMIT_PARKING: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_parking"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
