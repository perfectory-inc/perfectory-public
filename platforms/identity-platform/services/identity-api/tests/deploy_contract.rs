//! Independent Identity build and deploy contract.

use std::error::Error;
use std::fs;
use std::path::PathBuf;

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn runtime_image_builds_from_the_lock_and_runs_as_no_root() -> TestResult {
    let contents = read_area_file("services/identity-api/Dockerfile")?;
    assert!(contents.contains("cargo build --locked --release"));
    assert!(contents.contains("USER 10001:10001"));
    Ok(())
}

#[test]
fn provisioner_ships_in_the_runtime_image_with_least_privilege() -> TestResult {
    let grants = read_area_file("infra/compose/grant-identity-runtime-access.sql")?;
    let dockerfile = read_area_file("services/identity-api/Dockerfile")?;

    for required in [
        "identity-service-provisioner --bin identity-service-provisioner",
        "/usr/local/bin/identity-service-provisioner",
    ] {
        assert!(
            dockerfile.contains(required),
            "runtime image is missing {required}"
        );
    }
    for required in [
        "GRANT SELECT, INSERT, UPDATE ON identity.service_principal",
        "GRANT SELECT ON identity.service_capability_grant TO :\"identity_provisioner_role\"",
        "GRANT SELECT, INSERT ON identity.service_capability_grant_record",
        "GRANT SELECT, INSERT ON identity.service_principal_record",
    ] {
        assert!(
            grants.contains(required),
            "provisioner ACL is missing {required}"
        );
    }
    assert!(!grants.contains("GRANT ALL"));
    // The grant ledger is append-only: no role may delete or rewrite a record.
    assert!(!grants.contains("DELETE ON identity.service_capability_grant"));
    assert!(!grants.contains("UPDATE ON identity.service_capability_grant"));
    assert!(!grants.contains("DELETE ON identity.service_principal_record"));
    assert!(!grants.contains("UPDATE ON identity.service_principal_record"));
    Ok(())
}

/// Reads a path relative to the **area** root, `platforms/identity-platform`.
///
/// It was named `read_repo_file`, which reads as the repository root. Sibling tests in other areas
/// do resolve against the repository root, so the wrong name made this file's paths look like
/// repository paths when they are area paths.
fn read_area_file(relative: &str) -> Result<String, std::io::Error> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(root.join(relative))
}
