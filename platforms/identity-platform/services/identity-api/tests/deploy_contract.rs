//! Independent Identity build and deploy contract.

use std::error::Error;
use std::fs;
use std::path::PathBuf;

type TestResult = Result<(), Box<dyn Error>>;

/// The Identity CI workflow moved from the workspace-local
/// `.github/workflows/ci.yml` to the monorepo root as
/// `.github/workflows/identity-ci.yml`, so it is reached by climbing out of
/// the workspace root that [`read_area_file`] resolves against. (Secret
/// scanning moved to the root `secret-scan.yml` workflow.)
const IDENTITY_CI_WORKFLOW: &str = "../../.github/workflows/identity-ci.yml";

#[test]
fn runtime_images_are_locked_non_root_and_health_checked() -> TestResult {
    for dockerfile in [
        "services/identity-api/Dockerfile",
        "services/identity-policy-worker/Dockerfile",
    ] {
        let contents = read_area_file(dockerfile)?;
        assert!(contents.contains("cargo build --locked --release"));
        assert!(contents.contains("USER 10001:10001"));
        assert!(contents.contains("HEALTHCHECK"));
        assert!(
            contents
                .lines()
                .filter(|line| line.starts_with("FROM "))
                .all(|line| line.contains("@sha256:")),
            "{dockerfile} has a mutable FROM"
        );
        assert!(!contents.contains("apt-get install"));
        assert!(!contents.contains("latest"));
        assert!(!contents.contains("FROM busybox:"));
        assert!(!contents.contains("/usr/local/bin/busybox"));
    }
    assert!(read_area_file("services/identity-api/Dockerfile")?
        .contains("CMD [\"/usr/local/bin/identity-api\", \"--healthcheck\"]"));
    assert!(
        read_area_file("services/identity-policy-worker/Dockerfile")?
            .contains("CMD [\"/usr/local/bin/identity-policy-worker\", \"--healthcheck\"]")
    );
    Ok(())
}

#[test]
fn worker_healthcheck_validates_config_and_read_only_database_readiness() -> TestResult {
    let main = read_area_file("services/identity-policy-worker/src/main.rs")?;
    for required in [
        "WorkerConfig::from_env()?",
        "check_worker_readiness(&config).await",
        "SELECT 1 FROM identity.outbox_event LIMIT 0",
        ".connect(&config.database_url)",
    ] {
        assert!(
            main.contains(required),
            "worker healthcheck is missing {required}"
        );
    }
    assert!(!main.contains("if Cli::parse().healthcheck {\n        return Ok(());"));

    Ok(())
}

#[test]
fn ci_verifies_the_area_and_its_live_database_contracts() -> TestResult {
    let ci = read_area_file(IDENTITY_CI_WORKFLOW)?;
    for required in [
        // Full-workspace fmt/clippy/test verification is owned by the
        // single SSOT command (replaces the standalone build/fmt/clippy/test jobs);
        // xtask clippy --all-targets + test --workspace --all-features compiles+checks
        // the whole workspace.
        "cargo xtask verify identity",
        "Run identity live database contracts",
    ] {
        assert!(ci.contains(required), "CI is missing {required}");
    }
    Ok(())
}

#[test]
fn runtime_role_cannot_modify_staff_profile_fields() -> TestResult {
    let grants = read_area_file("infra/compose/grant-identity-runtime-access.sql")?;

    assert!(grants.contains("REVOKE UPDATE ON identity.staff FROM :\"identity_api_role\";"));
    assert!(grants.contains("GRANT SELECT, INSERT ON identity.staff TO :\"identity_api_role\";"));
    assert!(!grants
        .contains("GRANT SELECT, INSERT, UPDATE ON identity.staff TO :\"identity_api_role\";"));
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
        "GRANT INSERT ON identity.outbox_event TO :\"identity_provisioner_role\"",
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
