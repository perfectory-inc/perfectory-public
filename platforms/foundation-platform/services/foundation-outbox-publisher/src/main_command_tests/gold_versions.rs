//! The Gold versions builds' and takeover sides' commands, apart from `main_command_tests`
//! (one file stays under the repository's line limit).

use crate::{parse_command, Command, KindVersions, Table};

#[test]
fn build_versions_commands_are_explicit() -> anyhow::Result<()> {
    for (name, command) in [
        ("build-place-id-versions", Command::BuildPlaceIdVersions),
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
fn a_gold_versions_build_is_a_command() -> anyhow::Result<()> {
    assert_eq!(
        parse_command([
            "foundation-outbox-publisher",
            "build-factory-industry-versions"
        ])?,
        Command::KindVersions(Table(KindVersions("build-factory-industry-versions")))
    );
    Ok(())
}
