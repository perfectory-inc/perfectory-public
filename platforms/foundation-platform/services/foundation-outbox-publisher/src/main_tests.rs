use super::{kind_versions_build::kind_builds, parse_command, Command, KindVersions, Table};

/// `describe-checks` answers for the lanes the driver builds: each is a command of this program, its
/// name the registry's alone (SSOT item 35), and a name the registry lacks is clap's error.
#[test]
fn every_lane_the_driver_builds_is_a_command() -> anyhow::Result<()> {
    for kind in kind_builds() {
        assert_eq!(
            parse_command(["foundation-outbox-publisher", kind.job])?,
            Command::KindVersions(Table(KindVersions(kind.job))),
        );
        assert!(
            crate::kind_versions_build::named(kind.job).is_some(),
            "{}",
            kind.job
        );
    }
    assert!(parse_command(["foundation-outbox-publisher", "build-nothing-versions"]).is_err());
    Ok(())
}
