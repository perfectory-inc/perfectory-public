//! Foundation CI's inputs and its one schema executor.

#![allow(clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(4)
        .expect("foundation-api must be nested under the repository root")
        .to_path_buf()
}

fn read(relative: &str) -> String {
    let path = repo_root().join(relative);
    let message = format!("read {}", path.display());
    fs::read_to_string(&path).expect(&message)
}

fn require_all(haystack: &str, needles: &[&str], context: &str) {
    for needle in needles {
        assert!(
            haystack.contains(needle),
            "{context} must contain {needle:?}"
        );
    }
}

/// One embedded migrator for the whole package. The library defines it and both readers use it:
/// the runner applies it, and `/readyz` compares the running database against it. A second
/// embedding in the runner would let the two disagree about what "complete" means — the probe
/// would pass a database the runner considers unfinished, or refuse one it built.
fn assert_one_embedded_migrator(migrator: &str) {
    let library = read("platforms/foundation-platform/services/foundation-api/src/lib.rs");
    require_all(
        &library,
        &["pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!(\"../../migrations\")"],
        "canonical Foundation migrator definition",
    );
    require_all(
        migrator,
        &["use foundation_api::MIGRATOR", "MIGRATOR.run(&pool).await?"],
        "canonical Foundation migration runner",
    );
    assert!(
        !migrator.contains("sqlx::migrate!"),
        "the migration runner must use the library's migrator, not embed a second one"
    );
}

#[test]
fn foundation_ci_takes_its_inputs_and_preflights_the_static_release_toolchain() {
    let foundation_ci = read(".github/workflows/foundation-ci.yml");
    // Area workflows take their inputs from the change-scope contract (root ADR-0202).
    let change_scope: serde_json::Value =
        serde_json::from_str(&read("tools/ci/change-scope.json")).expect("parse change scope");

    // Foundation CI is a scoped workflow too (root ADR-0313): its inputs are in the contract, and a
    // change to the contract itself reruns every scoped workflow. An `@<workflow>` item stands for
    // that workflow's paths (scripts/ci/change_scope.py expand_references, one level).
    let workflows = &change_scope["workflows"];
    let foundation_inputs: Vec<&serde_json::Value> = workflows["foundation-ci.yml"]["paths"]
        .as_array()
        .expect("foundation-ci.yml is a scoped workflow")
        .iter()
        .flat_map(|item| {
            item.as_str().and_then(|s| s.strip_prefix('@')).map_or_else(
                || vec![item],
                |name| {
                    workflows[name]["paths"]
                        .as_array()
                        .expect("an `@` item names a scoped workflow")
                        .iter()
                        .collect()
                },
            )
        })
        .collect();
    for (input, why) in [
        ("scripts/tiles/**", "the static-release toolchain installer"),
        (
            "scripts/verify/integration.sh",
            "its disposable-DB integration provisioner",
        ),
    ] {
        assert!(
            foundation_inputs.iter().any(|glob| *glob == input),
            "Foundation CI must take {why} ({input}) as an input"
        );
    }
    require_all(
        &foundation_ci,
        &[
            "static_release_toolchain_contract.py install",
            "--platform linux-x86_64",
            "--platform windows-x86_64",
            "verify-static-release-toolchain",
        ],
        "Foundation executable-toolchain preflight",
    );
}

#[test]
fn canonical_foundation_migrator_is_the_only_schema_executor() {
    let integration = read("scripts/verify/integration.sh");
    let foundation_ci = read(".github/workflows/foundation-ci.yml");
    let migrator =
        read("platforms/foundation-platform/services/foundation-api/src/bin/foundation-migrate.rs");
    let build_script = read("platforms/foundation-platform/services/foundation-api/build.rs");
    let canonical = "cargo run --locked --quiet -p foundation-api --bin foundation-migrate";

    assert_one_embedded_migrator(&migrator);
    assert_eq!(
        build_script
            .matches("cargo:rerun-if-changed=../../migrations")
            .count(),
        1,
        "Cargo must invalidate the embedded migrator when a migration file is added or removed"
    );

    for (label, contents) in [
        ("disposable integration harness", integration.as_str()),
        ("Foundation CI", foundation_ci.as_str()),
    ] {
        assert!(
            contents.contains(canonical),
            "{label} must invoke the canonical embedded SQLx migrator"
        );
        for duplicated_ledger_knowledge in ["migration_files=", "migration_ledger="] {
            assert!(
                !contents.contains(duplicated_ledger_knowledge),
                "{label} must leave embedded migration/ledger validation to SQLx in foundation-migrate: {duplicated_ledger_knowledge}"
            );
        }
    }
    assert!(
        !integration.contains("_sqlx_migrations"),
        "the disposable integration harness must not inspect SQLx's private ledger table outside foundation-migrate"
    );

    assert!(!integration.contains("PREPARE_SQL=("));
    assert!(!foundation_ci.contains("cargo install sqlx-cli"));
    assert!(!foundation_ci.contains("sqlx migrate run"));

    let migration_dir = repo_root().join("platforms/foundation-platform/migrations");
    let migration_names = fs::read_dir(&migration_dir)
        .expect("read Foundation migration directory")
        .map(|entry| entry.expect("read Foundation migration entry"))
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "sql")
        })
        .map(|entry| {
            entry
                .file_name()
                .into_string()
                .expect("migration filenames must be UTF-8")
        })
        .collect::<Vec<_>>();
    assert!(!migration_names.is_empty());

    for migration in migration_names {
        assert!(
            !build_script.contains(&migration),
            "the Cargo invalidation guard must watch the migration directory, not pin {migration}"
        );
        for (label, contents) in [
            ("disposable integration harness", integration.as_str()),
            ("Foundation CI", foundation_ci.as_str()),
        ] {
            assert!(
                !contents.contains(&migration),
                "{label} must discover migrations through foundation-migrate, not pin {migration}"
            );
        }
    }
}
