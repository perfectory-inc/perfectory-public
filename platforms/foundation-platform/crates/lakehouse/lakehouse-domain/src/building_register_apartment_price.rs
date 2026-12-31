//! Headerless HUB apartment-price observations.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 18] = hub_release_columns([
    "mgmt_key",
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "base_date",
    "price_won",
    "notice_date",
]);

/// The apartment prices of every vintage, stored as versions.
///
/// The Silver refresh lane compares into it. The first vintage is stored whole, then per vintage
/// only the rows of the `(mgmt_key, base_date)` keys whose rows changed and a removal marker per
/// vanished key. Any vintage is the newest version of every key at or before it
/// (`unit_official_price_stage` reads it so).
///
/// A correction notice repeats a key within a vintage, so a key's version is all of its
/// rows of one commit: ordered by the vintage, then the commit's instant (a vintage loaded
/// again after a partial load), every tie current.
pub const SILVER_BUILDING_REGISTER_APARTMENT_PRICE: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_register_apartment_price"),
    &["mgmt_key", "base_date"],
    &["pnu", "mgmt_key", "base_date"],
    &COLUMNS,
);
