//! HUB 건축인허가 대수선: one row per repaired structural part of a permit.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table, PERMIT_ON_A_LOT},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 18] = hub_release_columns([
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

/// Append-only major-repair observations. Values stay the provider's text.
///
/// A permit's rows on one parcel are one version (`keep_ties`, equal rows and all): a monthly release
/// appends every row of the ones that changed and a removal marker per one that is gone.
pub const SILVER_BUILDING_PERMIT_MAJOR_REPAIR: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_major_repair"),
    PERMIT_ON_A_LOT,
    &["pnu", "permit_mgmt_key"],
    &COLUMNS,
);
