//! The Gold versions builds' and takeover sides' commands, apart from `main_command_tests`
//! (one file stays under the repository's line limit).

use crate::{parse_command, Command, KindVersions, Table};

#[test]
fn build_versions_commands_are_explicit() -> anyhow::Result<()> {
    for (name, command) in [
        (
            "build-lineage-review-queue-versions",
            Command::BuildLineageReviewQueueVersions,
        ),
        ("build-place-id-versions", Command::BuildPlaceIdVersions),
        ("build-place-link-versions", Command::BuildPlaceLinkVersions),
        (
            "build-parcel-register-masters-dataset-versions",
            Command::BuildRegisterMastersDatasetVersions,
        ),
        (
            "build-parcel-demolitions-dataset-versions",
            Command::BuildDemolitionsDatasetVersions,
        ),
        (
            "build-parcel-energy-dataset-versions",
            Command::BuildEnergyDatasetVersions,
        ),
        (
            "build-parcel-factories-dataset-versions",
            Command::BuildFactoriesDatasetVersions,
        ),
        (
            "build-parcel-ownership-dataset-versions",
            Command::BuildOwnershipDatasetVersions,
        ),
        (
            "build-parcel-land-dataset-versions",
            Command::BuildParcelLandDatasetVersions,
        ),
        (
            "build-unit-official-price-versions",
            Command::BuildUnitOfficialPriceVersions,
        ),
        ("export-scoring-pairs", Command::ExportScoringPairs),
        ("run-tile-step", Command::RunTileStep),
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
        Command::KindVersions(Table(KindVersions("build-parcel-nearby-versions")))
    );
    assert_eq!(
        parse_command([
            "foundation-outbox-publisher",
            "export-gold-versions-change-set"
        ])?,
        Command::ExportGoldVersionsChangeSet
    );
    assert_eq!(
        parse_command(["foundation-outbox-publisher", "check-parcel-numbers"])?,
        Command::CheckParcelNumbers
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
