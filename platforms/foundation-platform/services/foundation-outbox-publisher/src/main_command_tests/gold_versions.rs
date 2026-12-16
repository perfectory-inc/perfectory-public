//! The Gold versions builds' and takeover sides' commands, apart from `main_command_tests`
//! (one file stays under the repository's line limit).

use crate::{parse_command, Command};

#[test]
fn build_versions_commands_are_explicit() -> anyhow::Result<()> {
    for (name, command) in [
        (
            "build-parcel-register-masters-versions",
            Command::BuildParcelRegisterMastersVersions,
        ),
        (
            "build-parcel-demolitions-versions",
            Command::BuildParcelDemolitionsVersions,
        ),
        (
            "build-parcel-energy-versions",
            Command::BuildParcelEnergyVersions,
        ),
        (
            "build-parcel-sub-parcels-versions",
            Command::BuildParcelSubParcelsVersions,
        ),
        (
            "build-parcel-building-permits-versions",
            Command::BuildParcelBuildingPermitsVersions,
        ),
        (
            "build-lineage-review-queue-versions",
            Command::BuildLineageReviewQueueVersions,
        ),
        (
            "build-parcel-ownership-versions",
            Command::BuildParcelOwnershipVersions,
        ),
        (
            "build-parcel-zoning-versions",
            Command::BuildParcelZoningVersions,
        ),
        (
            "build-parcel-price-versions",
            Command::BuildParcelPriceVersions,
        ),
        (
            "build-parcel-characteristics-versions",
            Command::BuildParcelCharacteristicsVersions,
        ),
        (
            "build-parcel-forest-ledger-versions",
            Command::BuildParcelForestLedgerVersions,
        ),
        (
            "build-parcel-transfer-history-versions",
            Command::BuildParcelTransferHistoryVersions,
        ),
        (
            "build-parcel-land-rights-versions",
            Command::BuildParcelLandRightsVersions,
        ),
        (
            "build-parcel-regulation-zones-versions",
            Command::BuildParcelRegulationZonesVersions,
        ),
        (
            "build-parcel-real-transaction-versions",
            Command::BuildParcelRealTransactionVersions,
        ),
        (
            "build-parcel-panel-versions",
            Command::BuildParcelPanelVersions,
        ),
        (
            "build-building-profile-versions",
            Command::BuildBuildingProfileVersions,
        ),
        (
            "build-parcel-factories-versions",
            Command::BuildParcelFactoriesVersions,
        ),
        (
            "build-parcel-public-auction-versions",
            Command::BuildParcelPublicAuctionVersions,
        ),
        ("build-unit-price-versions", Command::BuildUnitPriceVersions),
        ("build-place-id-versions", Command::BuildPlaceIdVersions),
        ("build-place-link-versions", Command::BuildPlaceLinkVersions),
        (
            "build-unit-official-price-versions",
            Command::BuildUnitOfficialPriceVersions,
        ),
        (
            "build-parcel-court-auction-versions",
            Command::BuildParcelCourtAuctionVersions,
        ),
        (
            "export-parcel-boundary-handoff",
            Command::ExportParcelBoundaryHandoff,
        ),
        (
            "build-parcel-boundary-served-versions",
            Command::BuildParcelBoundaryServedVersions,
        ),
        ("run-tile-step", Command::RunTileStep),
        (
            "build-administrative-boundary-versions",
            Command::BuildAdministrativeBoundaryVersions,
        ),
        (
            "build-industrial-complex-boundary-versions",
            Command::BuildIndustrialComplexBoundaryVersions,
        ),
        (
            "build-search-name-versions",
            Command::BuildSearchNameVersions,
        ),
        ("run-map-edit-fold", Command::RunMapEditFold),
    ] {
        assert_eq!(
            parse_command(["foundation-outbox-publisher", name])?,
            command,
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn build_parcel_nearby_versions_command_is_explicit() -> anyhow::Result<()> {
    assert_eq!(
        parse_command([
            "foundation-outbox-publisher",
            "build-parcel-nearby-versions"
        ])?,
        Command::BuildParcelNearbyVersions
    );
    assert_eq!(
        parse_command([
            "foundation-outbox-publisher",
            "export-gold-versions-change-set"
        ])?,
        Command::ExportGoldVersionsChangeSet
    );
    Ok(())
}

#[test]
fn gold_takeover_side_commands_are_explicit() -> anyhow::Result<()> {
    assert_eq!(
        parse_command(["foundation-outbox-publisher", "export-gold-takeover-sides"])?,
        Command::ExportGoldTakeoverSides
    );
    assert_eq!(
        parse_command(["foundation-outbox-publisher", "show-gold-takeover-switch"])?,
        Command::ShowGoldTakeoverSwitch
    );
    assert_eq!(
        parse_command(["foundation-outbox-publisher", "query-takeover-sides"])?,
        Command::QueryTakeoverSides
    );
    Ok(())
}
