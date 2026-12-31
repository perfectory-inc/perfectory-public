//! The HUB `|` bulk lanes that are named in code, each one row of a list.
//!
//! A lane is its environment prefix, its Silver table and its source contract; the shared streaming engine
//! (`hub_register_silver_export`) does the rest. A lane of a family file has nothing here
//! (`hub_family_silver_export`).

use foundation_shared_kernel::settings::prefixes;
use lakehouse_domain::LakehouseTableContract;

use crate::hub_register_silver_export::{self, Layout};

/// One lane's export.
#[derive(Clone, Copy, Debug)]
pub struct HubRegisterLane {
    env_prefix: &'static str,
    table: &'static LakehouseTableContract,
    /// The lane's source contract, embedded once: the export reads its layout and the Silver refresh reads its
    /// release rules from these same bytes.
    pub contract: &'static str,
}

impl HubRegisterLane {
    pub(crate) fn layout(self) -> anyhow::Result<Layout> {
        Layout::parse(self.contract, self.table)
    }

    /// Exports the selected ZIP as a complete Silver handoff.
    ///
    /// # Errors
    /// Fails on invalid configuration, source layout/integrity or publication errors.
    pub async fn run(self) -> anyhow::Result<()> {
        hub_register_silver_export::run(self.env_prefix, self.layout()?).await
    }
}

/// `NAME = TABLE, contract;`: the lane `NAME` reads its settings under `prefixes::NAME`.
macro_rules! lanes {
    ($($(#[$doc:meta])* $name:ident = $table:ident, $contract:expr;)*) => {
        $(
            $(#[$doc])*
            pub const $name: HubRegisterLane = HubRegisterLane {
                env_prefix: prefixes::$name,
                table: &lakehouse_domain::$table,
                contract: $contract,
            };
        )*
        #[cfg(test)]
        pub(crate) const ALL: &[HubRegisterLane] = &[$($name),*];
    };
}

lanes! {
    /// 월별 건물 전기.
    ENERGY_ELECTRICITY = SILVER_BUILDING_ENERGY_MONTHLY_ELECTRICITY,
        include_str!("../../../../datasets/silver/building-energy-monthly-electricity/hub-building-energy-monthly-electricity-source-objects.json");
    /// 월별 건물 가스.
    ENERGY_GAS = SILVER_BUILDING_ENERGY_MONTHLY_GAS,
        include_str!("../../../../datasets/silver/building-energy-monthly-gas/hub-building-energy-monthly-gas-source-objects.json");
    /// 건축물 정기점검이력.
    MAINTENANCE_REGULAR_INSPECTION = SILVER_BUILDING_MAINTENANCE_REGULAR_INSPECTION_HISTORY,
        include_str!("../../../../datasets/silver/building-maintenance-regular-inspection-history/hub-building-maintenance-regular-inspection-history-source-objects.json");
    /// 건축인허가 부설주차장, keyed by row.
    PERMIT_ANNEX_PARKING = SILVER_BUILDING_PERMIT_ANNEX_PARKING,
        include_str!("../../../../datasets/silver/building-permit-annex-parking/hub-building-permit-annex-parking-source-objects.json");
    /// 건축인허가 기본개요.
    PERMIT_BASIS = SILVER_BUILDING_PERMIT_BASIS_OUTLINE,
        include_str!("../../../../datasets/silver/building-permit-basis-outline/hub-building-permit-basis-outline-source-objects.json");
    /// 건축인허가 동별개요.
    PERMIT_BUILDING_OUTLINE = SILVER_BUILDING_PERMIT_BUILDING_OUTLINE,
        include_str!("../../../../datasets/silver/building-permit-building-outline/hub-building-permit-building-outline-source-objects.json");
    /// 철거멸실관리대장, keyed by row.
    PERMIT_DEMOLITION_LOSS = SILVER_BUILDING_PERMIT_DEMOLITION_LOSS,
        include_str!("../../../../datasets/silver/building-permit-demolition-loss/hub-building-permit-demolition-loss-source-objects.json");
    /// 건축인허가 층별개요.
    PERMIT_FLOOR_OVERVIEW = SILVER_BUILDING_PERMIT_FLOOR_OVERVIEW,
        include_str!("../../../../datasets/silver/building-permit-floor-overview/hub-building-permit-floor-overview-source-objects.json");
    /// 건축인허가 대수선, keyed by row.
    PERMIT_MAJOR_REPAIR = SILVER_BUILDING_PERMIT_MAJOR_REPAIR,
        include_str!("../../../../datasets/silver/building-permit-major-repair/hub-building-permit-major-repair-source-objects.json");
    /// 건축인허가 주차장.
    PERMIT_PARKING = SILVER_BUILDING_PERMIT_PARKING,
        include_str!("../../../../datasets/silver/building-permit-parking/hub-building-permit-parking-source-objects.json");
    /// 건축인허가 대지위치.
    PERMIT_SITE_LOCATION = SILVER_BUILDING_PERMIT_SITE_LOCATION,
        include_str!("../../../../datasets/silver/building-permit-site-location/hub-building-permit-site-location-source-objects.json");
    /// 공작물관리대장, keyed by row.
    PERMIT_STRUCTURE_LEDGER = SILVER_BUILDING_PERMIT_STRUCTURE_LEDGER,
        include_str!("../../../../datasets/silver/building-permit-structure-ledger/hub-building-permit-structure-ledger-source-objects.json");
    /// 건축인허가 가설건축물, keyed by row.
    PERMIT_TEMPORARY_BUILDING = SILVER_BUILDING_PERMIT_TEMPORARY_BUILDING,
        include_str!("../../../../datasets/silver/building-permit-temporary-building/hub-building-permit-temporary-building-source-objects.json");
    /// apartment-price.
    APARTMENT_PRICE = SILVER_BUILDING_REGISTER_APARTMENT_PRICE,
        include_str!("../../../../datasets/silver/building-register-apartment-price/hub-building-register-apartment-price-source-objects.json");
    /// exclusive-unit.
    EXCLUSIVE_UNIT = SILVER_BUILDING_REGISTER_EXCLUSIVE_UNIT,
        include_str!("../../../../datasets/silver/building-register-exclusive-unit/hub-building-register-exclusive-unit-source-objects.json");
    /// 총괄표제부.
    REGISTER_MASTER = SILVER_BUILDING_REGISTER_MASTER,
        include_str!("../../../../datasets/silver/building-register-master/hub-building-register-master-source-objects.json");
    /// 부속지번, two PNUs a row.
    REGISTER_SUB_PARCEL = SILVER_BUILDING_REGISTER_SUB_PARCEL,
        include_str!("../../../../datasets/silver/building-register-sub-parcel/hub-building-register-sub-parcel-source-objects.json");
    /// 주택인허가 기본개요, keyed by 관리주택대장PK.
    HOUSING_PERMIT_BASIS_OUTLINE = SILVER_HOUSING_PERMIT_BASIS_OUTLINE,
        include_str!("../../../../datasets/silver/housing-permit-basis-outline/hub-housing-permit-basis-outline-source-objects.json");
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_contract_layout_matches_its_silver_table() -> anyhow::Result<()> {
        super::ALL
            .iter()
            .try_for_each(|lane| lane.layout().map(drop))
    }
}
