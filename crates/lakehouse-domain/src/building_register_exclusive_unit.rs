//! HUB exclusive-unit observations bridging management keys and unit labels.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 19] = hub_release_columns([
    "mgmt_key",
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "dong_name",
    "ho_name",
    "floor_kind",
    "floor_no",
]);

/// Append-only observations; management-key and unit-label uniqueness are not assumed.
///
/// A monthly release appends only its changed units and a removal marker per vanished unit; a
/// unit's version is its newest vintage's rows, and of a vintage loaded again, the later
/// commit's.
pub const SILVER_BUILDING_REGISTER_EXCLUSIVE_UNIT: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_register_exclusive_unit"),
    &["mgmt_key"],
    &["pnu", "mgmt_key", "dong_name", "ho_name"],
    &COLUMNS,
);
