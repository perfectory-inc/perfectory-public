//! HUB 월별 건물 에너지(전기·가스): each 지번's usage rows of one month.

use crate::{
    hub_lane_family::{hub_release_columns, hub_release_table},
    lakehouse::{LakehouseColumn, LakehouseTableContract},
};

const COLUMNS: [LakehouseColumn; 15] = hub_release_columns([
    "use_ym",
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
    "usage_amount",
]);

/// The provider names no key: a 지번's rows of a month are one version (its 순번 is not stable between
/// publications).
const MONTH_AND_LOT: [&str; 6] = [
    "use_ym",
    "sigungu_cd",
    "bjdong_cd",
    "san_gubun",
    "bonbeon",
    "bubeon",
];

/// Append-only monthly 전기 usage rows by 지번. Values stay the provider's text.
///
/// One release is one usage month: it appends only the 지번 of that month whose rows changed and
/// a removal marker per 지번 of that month it no longer holds; other months are not compared
/// (`bucket_scope` release). A later publication of a month outranks the earlier
/// by its vintage.
pub const SILVER_BUILDING_ENERGY_MONTHLY_ELECTRICITY: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_energy_monthly_electricity"),
    &MONTH_AND_LOT,
    &["pnu", "use_ym"],
    &COLUMNS,
);

/// Append-only monthly 가스 usage rows by 지번. Values stay the provider's text.
///
/// One release is one usage month: it appends only the 지번 of that month whose rows changed and
/// a removal marker per 지번 of that month it no longer holds; other months are not compared
/// (`bucket_scope` release). A later publication of a month outranks the earlier
/// by its vintage.
pub const SILVER_BUILDING_ENERGY_MONTHLY_GAS: LakehouseTableContract = hub_release_table(
    crate::TableName::new("silver.building_energy_monthly_gas"),
    &MONTH_AND_LOT,
    &["pnu", "use_ym"],
    &COLUMNS,
);
