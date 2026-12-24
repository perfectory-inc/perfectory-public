//! HUB 건축인허가 부설주차장: one row per annex parking parcel of a permit.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 19] = hub_release_columns([
    // The SHA-256 of the row: one permit holds several annex rows, so 관리허가대장PK does not part
    // them.
    "mgmt_key",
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

/// Append-only annex parking observations, keyed by their own content. Values stay the provider's text.
///
/// A row is its own key: a monthly release appends only rows it has not held and a removal
/// marker per row it no longer holds. Repeated rows stay one key's set.
pub const SILVER_BUILDING_PERMIT_ANNEX_PARKING: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_annex_parking"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
