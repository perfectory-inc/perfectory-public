//! Independent Foundation build and deploy contract.

use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

type TestResult = Result<(), Box<dyn Error>>;

// These files are the immutable launch baseline. Later schema changes are
// append-only SQLx migrations and must not make this historical hash change.
const FOUNDATION_BASELINE_MIGRATIONS: [&str; 4] = [
    "20260719000001_foundation_platform_schema.sql",
    "20260719000002_foundation_platform_constraints.sql",
    "20260719000003_foundation_platform_indexes.sql",
    "20260719000004_foundation_platform_foreign_keys.sql",
];

#[test]
fn images_build_from_the_lock_and_run_as_no_root() -> TestResult {
    let build = read_area_file("orchestration/deploy/Dockerfile.programs")?;
    assert!(build.contains("--locked"));
    for dockerfile in [
        "services/foundation-api/Dockerfile",
        "orchestration/deploy/Dockerfile.aws-services",
    ] {
        let contents = read_area_file(dockerfile)?;
        assert!(contents.contains("USER 10001:10001"), "{dockerfile}");
    }
    Ok(())
}

#[test]
fn api_image_carries_the_repository_files_it_reads_at_run_time() -> TestResult {
    let dockerfile = read_area_file("services/foundation-api/Dockerfile")?;
    let runtime = dockerfile
        .split("AS runtime")
        .nth(1)
        .ok_or("the Dockerfile has no runtime stage")?;
    // Each file a route reads at run time, and the variable that tells the route where it is.
    for (source, variable) in [
        (
            "docs/catalog/pipeline-graph.v1.json",
            foundation_shared_kernel::settings::names::PIPELINE_GRAPH_REGISTRY_PATH,
        ),
        (
            "orchestration/jobs.v1.json",
            "FOUNDATION_PLATFORM_SCHEDULED_JOBS_PATH",
        ),
    ] {
        let copy = runtime
            .lines()
            .find(|line| line.starts_with(&format!("COPY {source} ")))
            .ok_or_else(|| format!("the runtime image does not copy {source}"))?;
        let destination = copy
            .split_whitespace()
            .last()
            .ok_or_else(|| format!("the COPY of {source} names no destination"))?;
        assert!(
            runtime.contains(&format!("ENV {variable}={destination}")),
            "{variable} must name where the image put {source}"
        );
    }
    Ok(())
}

#[test]
fn foundation_api_cannot_write_parcel_publication_ledgers_directly() -> TestResult {
    let grants = read_area_file("infra/compose/grant-foundation-runtime.sql")?;
    for protected_table in [
        "catalog.parcel_publication_source_evidence",
        "serving_postgis.parcel_boundary_mirror_rebuild_run",
        "serving_postgis.parcel_boundary_mirror",
        "serving_postgis.spatial_projection_load",
        "serving_postgis.parcel_boundary_publication",
    ] {
        assert!(
            grants.contains(protected_table),
            "runtime grants do not name protected parcel table {protected_table}"
        );
    }
    assert!(
        grants.contains("REVOKE INSERT, UPDATE, DELETE ON TABLE"),
        "parcel ledgers must be removed from foundation_api's blanket DML grant"
    );
    Ok(())
}

#[test]
fn r2_connection_contract_is_the_single_non_secret_source_for_examples() -> TestResult {
    let contract_text = read_area_file("config/r2-connections.contract.json")?;
    let contract: serde_json::Value = serde_json::from_str(&contract_text)?;
    assert_eq!(contract["schema_version"], 2);
    assert_eq!(contract["provider"], "cloudflare-r2");

    let connections = contract["connections"]
        .as_object()
        .ok_or("R2 connection contract must contain an object of connections")?;
    let example = read_area_file(".env.example")?;
    let local_example = read_area_file(".env.local.example")?;

    for (purpose, connection) in connections {
        let required_env = connection["required_env"]
            .as_array()
            .ok_or_else(|| format!("R2 connection {purpose} has no required_env array"))?;
        for key in required_env {
            let key = key
                .as_str()
                .ok_or_else(|| format!("R2 connection {purpose} has a non-string env key"))?;
            assert_eq!(
                env_assignment_count(&example, key),
                1,
                ".env.example must declare {key} exactly once"
            );
            assert_eq!(
                env_assignment_count(&local_example, key),
                1,
                ".env.local.example must declare {key} exactly once"
            );
        }

        let expected_values = connection["expected_values"]
            .as_object()
            .ok_or_else(|| format!("R2 connection {purpose} has no expected_values object"))?;
        for (key, expected) in expected_values {
            let expected = expected.as_str().ok_or_else(|| {
                format!("R2 connection {purpose} has a non-string value for {key}")
            })?;
            // A developer's examples name the local profile's dev bucket: production is its operational tasks' alone.
            let expected = if key == foundation_shared_kernel::settings::names::R2_LAKEHOUSE_BUCKET
            {
                "foundation-platform-lakehouse-dev"
            } else {
                expected
            };
            assert_eq!(
                env_assignment(&example, key),
                Some(expected),
                ".env.example value for {key} drifted from the R2 connection contract"
            );
            assert_eq!(
                env_assignment(&local_example, key),
                Some(expected),
                ".env.local.example value for {key} drifted from the R2 connection contract"
            );
        }
    }

    Ok(())
}

#[test]
fn profile_gateway_policy_is_versioned_and_complete() -> TestResult {
    let contract: serde_json::Value =
        serde_json::from_str(&read_area_file("config/r2-connections.contract.json")?)?;
    assert_eq!(contract["schema_version"], 2);

    let gateway = contract["profile_gateway"]
        .as_object()
        .ok_or("R2 connection contract must contain profile_gateway")?;
    for key in [
        "worker_name",
        "connection",
        "r2_binding",
        "allowed_origins_binding",
        "public_base_url_env",
        "compatibility_date",
        "content_type",
        "cache_control",
    ] {
        assert!(
            gateway.get(key).is_some_and(serde_json::Value::is_string),
            "profile_gateway.{key} must be a string"
        );
    }
    let r2_binding = gateway["r2_binding"]
        .as_str()
        .ok_or("profile_gateway.r2_binding must be a string")?;
    assert!(r2_binding.starts_with("FOUNDATION_PLATFORM_"));
    assert!(!r2_binding.contains("_R2_"));

    let object_key = gateway["object_key"]
        .as_object()
        .ok_or("profile_gateway.object_key must be an object")?;
    for key in ["root", "artifact_id_pattern", "suffix"] {
        assert!(
            object_key
                .get(key)
                .is_some_and(serde_json::Value::is_string),
            "profile_gateway.object_key.{key} must be a string"
        );
    }

    let cors = gateway["cors"]
        .as_object()
        .ok_or("profile_gateway.cors must be an object")?;
    assert_eq!(
        cors["grammar"],
        "comma-separated-serialized-http-origins-v1"
    );
    assert_eq!(cors["allow_wildcard"], false);
    assert!(cors["accepted"].is_array());
    assert!(cors["rejected"].is_array());
    Ok(())
}

#[test]
fn profile_gateway_reuses_existing_public_url_and_cors_env_contract() -> TestResult {
    let contract: serde_json::Value =
        serde_json::from_str(&read_area_file("config/r2-connections.contract.json")?)?;
    let gateway = &contract["profile_gateway"];
    let expected = [
        (
            "allowed_origins_binding",
            foundation_shared_kernel::settings::names::CORS_ALLOWED_ORIGINS,
        ),
        (
            "public_base_url_env",
            "FOUNDATION_PLATFORM_R2_LAKEHOUSE_PUBLIC_BASE_URL",
        ),
    ];
    let example = read_area_file(".env.example")?;
    let local_example = read_area_file(".env.local.example")?;

    for (field, key) in expected {
        assert_eq!(gateway[field], key, "profile_gateway.{field} drifted");
        assert_eq!(
            env_assignment_count(&example, key),
            1,
            ".env.example must declare {key} exactly once"
        );
        assert_eq!(
            env_assignment_count(&local_example, key),
            1,
            ".env.local.example must declare {key} exactly once"
        );
    }
    Ok(())
}

/// How often an example declares `key`: as an assignment, or as a placeholder with no value yet (`# KEY=`),
/// for a setting is never blank.
fn env_assignment_count(contents: &str, key: &str) -> usize {
    let prefix = format!("{key}=");
    contents
        .lines()
        .filter(|line| line.trim_start_matches("# ").starts_with(&prefix))
        .count()
}

fn env_assignment<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key}=");
    contents.lines().find_map(|line| line.strip_prefix(&prefix))
}

#[test]
fn foundation_baseline_migration_set_is_complete() -> TestResult {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let migration_dir = root.join("migrations");
    // SQLx remains the SSOT for the complete migration set.
    let migrations = FOUNDATION_BASELINE_MIGRATIONS
        .iter()
        .map(|name| {
            let path = migration_dir.join(name);
            assert!(
                path.is_file(),
                "launch baseline migration is missing: {name}"
            );
            path
        })
        .collect::<Vec<_>>();
    let mut digest = Sha256::new();
    for path in migrations {
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or("migration filename is not UTF-8")?;
        digest.update(name.as_bytes());
        digest.update([0]);
        digest.update(fs::read(path)?);
        digest.update([0]);
    }
    let mut actual = String::with_capacity(64);
    for byte in digest.finalize() {
        write!(&mut actual, "{byte:02x}")?;
    }
    // Baseline hash. Rebased 2026-07-20 (three reviewed edits to migration 0001/0002):
    // (1) removed pg_dump's set_config('search_path','',false) — broke sqlx's
    //     _sqlx_migrations bookkeeping (42P01);
    // (2) CREATE SCHEMA catalog/serving_postgis -> IF NOT EXISTS — the Compose
    //     bootstrap pre-creates them, so the non-idempotent form hit 42P06.
    // (3) removed COMMENT ON EXTENSION postgis — a superuser-only op the
    //     least-privilege foundation_migrator cannot run (42501 on the Compose
    //     path). The extension COMMENT now lives once in the superuser bootstrap.
    // All behaviour-preserving; verified all 4 apply on live PG17 (bare + pre-seeded).
    assert_eq!(
        actual, "be6d934eca79848c2c60259df368b6232ba663705c5ef798e93313a949000caf",
        "the launch migration baseline was edited without review"
    );

    Ok(())
}

/// Reads a path relative to the **area** root, `platforms/foundation-platform`.
///
/// It was named `read_repo_file`, which reads as the repository root. Sibling tests do resolve
/// against the repository root, so the two conventions sit side by side and the wrong name made
/// this file's paths look like repository paths — `scripts/deploy/...` here is
/// `platforms/foundation-platform/scripts/deploy/...`, a different file from the one at the root.
fn read_area_file(relative: &str) -> Result<String, std::io::Error> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(root.join(relative))
}
