//! HUB 건축인허가 대지위치: one row per parcel a permit or a building stands on, the representative one marked.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 23] = hub_release_columns([
    // 관리대지위치관리번호: filled and distinct on every row of the 2026-10 edition.
    "mgmt_key",
    "permit_mgmt_key",
    "building_mgmt_key",
    "representative_flag",
    "sigungu_cd",
    "main_building_code",
    "main_building_name",
    "admin_dong_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "land_category_code",
    "land_category_name",
]);

/// Append-only site-parcel observations of permits and buildings. Values stay the provider's text.
///
/// A monthly release appends only its changed site rows and a removal marker per vanished
/// one; a site row's version is its newest vintage's rows.
pub const SILVER_BUILDING_PERMIT_SITE_LOCATION: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_permit_site_location"),
    &["mgmt_key"],
    &["pnu", "mgmt_key"],
    &COLUMNS,
);
