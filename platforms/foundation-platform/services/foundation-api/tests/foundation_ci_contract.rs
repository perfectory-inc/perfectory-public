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
fn canonical_foundation_migrator_is_the_only_schema_executor() {
    let ci = read(".github/workflows/ci.yml");
    // The Foundation jobs: the products beside them migrate their own databases with sqlx-cli.
    let foundation_ci = ci
        .split_once("\n  foundation-rust:\n")
        .and_then(|(_, after)| after.split_once("\n  gongzzang-web:\n"))
        .map(|(jobs, _)| jobs)
        .expect("ci.yml lists the Foundation jobs before the Gongzzang web's");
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

    assert!(
        foundation_ci.contains(canonical),
        "Foundation CI must invoke the canonical embedded SQLx migrator"
    );
    for duplicated_ledger_knowledge in ["migration_files=", "migration_ledger="] {
        assert!(
            !foundation_ci.contains(duplicated_ledger_knowledge),
            "Foundation CI must leave embedded migration/ledger validation to SQLx in foundation-migrate: {duplicated_ledger_knowledge}"
        );
    }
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
        assert!(
            !foundation_ci.contains(&migration),
            "Foundation CI must discover migrations through foundation-migrate, not pin {migration}"
        );
    }
}
