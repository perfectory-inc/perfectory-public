//! HUB 건축인허가 부설주차장: one row per annex parking parcel of a permit.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table, PERMIT_ON_A_LOT},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 17] = hub_release_columns([
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "permit_mgmt_key",
    "land_category_code",
    "land_category_name",
    "related_jibun_name",
]);

/// Append-only annex parking observations. Values stay the provider's text.
///
/// A permit's rows on one parcel are one version (`keep_ties`, equal rows and all): a monthly release
/// appends every row of the ones that changed and a removal marker per one that is gone.
pub const SILVER_BUILDING_PERMIT_ANNEX_PARKING: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_annex_parking"),
    PERMIT_ON_A_LOT,
    &["pnu", "permit_mgmt_key"],
    &COLUMNS,
);
