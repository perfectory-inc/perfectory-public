//! Headerless HUB 건축물 정기점검이력 through the shared streaming engine (root ADR-0402).

use crate::hub_register_silver_export::{self, Layout};

/// The lane's source contract, embedded once: the export reads its layout and the Silver refresh
/// reads its release rules from these same bytes (root ADR-0169).
pub const CONTRACT_JSON: &str = include_str!(
    "../../../../datasets/silver/building-maintenance-regular-inspection-history/hub-building-maintenance-regular-inspection-history-source-objects.json"
);

pub(crate) fn layout() -> anyhow::Result<Layout> {
    Layout::parse(
        CONTRACT_JSON,
        &lakehouse_domain::SILVER_BUILDING_MAINTENANCE_REGULAR_INSPECTION_HISTORY,
    )
}

/// Exports the selected national ZIP as a complete Silver handoff.
///
/// # Errors
/// Fails on invalid configuration, source layout/integrity or publication errors.
pub async fn run() -> anyhow::Result<()> {
    hub_register_silver_export::run(
        foundation_shared_kernel::settings::prefixes::MAINTENANCE_REGULAR_INSPECTION,
        layout()?,
    )
    .await
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_contract_layout_matches_the_silver_table() -> anyhow::Result<()> {
        super::layout().map(drop)
    }
}
