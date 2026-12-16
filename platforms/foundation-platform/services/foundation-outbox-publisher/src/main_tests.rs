use super::{kind_versions_build::KIND_BUILDS, parse_command, Command};

#[test]
fn parses_check_r2_runtime_target_command() {
    let command = parse_command(["foundation-outbox-publisher", "check-r2-runtime-target"])
        .expect("R2 runtime target command should parse");

    assert_eq!(command, Command::CheckR2RuntimeTarget);
}

#[test]
fn parses_canonical_release_proof_command() {
    let command = parse_command([
        "foundation-outbox-publisher",
        "write-canonical-release-proof",
    ])
    .expect("canonical release proof command should parse");

    assert_eq!(command, Command::WriteCanonicalReleaseProof);
}

/// `describe-checks` answers for the lanes the driver builds: each is a command of this program.
#[test]
fn every_lane_the_driver_builds_is_a_command() {
    for kind in KIND_BUILDS {
        assert!(
            parse_command(["foundation-outbox-publisher", kind.job]).is_ok(),
            "{} is no command",
            kind.job
        );
    }
}
