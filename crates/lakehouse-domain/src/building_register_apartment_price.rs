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

/// The apartment-price vintages stored as versions under the entity's name.
///
/// No table name says `versions`. The Silver refresh lane
/// compares into it.
///
/// The first vintage is stored whole, then per vintage only the rows of the
/// `(mgmt_key, base_date)` keys whose rows changed and a removal marker per vanished key. Any
/// vintage is the newest version of every key at or before it (`unit_official_price_stage`
/// reads it so). Basin's table of this name holds one full copy per vintage, and its versions are
/// [`SILVER_BUILDING_REGISTER_APARTMENT_PRICE_VERSIONS`], until Basin is switched off.
pub const SILVER_BUILDING_REGISTER_APARTMENT_PRICE: LakehouseTableContract =
    LakehouseTableContract {
        table_name: crate::TableName::new("silver.building_register_apartment_price"),
        ..SILVER_BUILDING_REGISTER_APARTMENT_PRICE_VERSIONS
    };

/// Basin's apartment-price versions beside its full copies.
///
/// The host's one-time migration writes it, equal per vintage to that
/// vintage's full copy on every source column. Lakekeeper holds this shape under the entity's
/// name, [`SILVER_BUILDING_REGISTER_APARTMENT_PRICE`].
///
/// A correction notice repeats a key within a vintage, so a key's version is all of its
/// rows of one commit: ordered by the vintage, then the commit's instant (a vintage loaded
/// again after a partial load), every tie current.
pub const SILVER_BUILDING_REGISTER_APARTMENT_PRICE_VERSIONS: LakehouseTableContract =
    hub_release_table(
        crate::TableName::new("silver.building_register_apartment_price_versions"),
        &["mgmt_key", "base_date"],
        &["pnu", "mgmt_key", "base_date"],
        &COLUMNS,
    );
