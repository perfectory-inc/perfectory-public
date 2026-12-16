use super::*;

#[test]
fn carried_legacy_releases_do_not_block_a_new_selection() {
    const CHILD: &str = "CARRIED_RELEASE_GUARD_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        carried_legacy_releases_case();
    } else {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "vector_tile_runtime_promote::tests::carried_legacy_releases_do_not_block_a_new_selection", "--nocapture"])
            .env(CHILD, "1")
            .env(foundation_shared_kernel::settings::names::RUNTIME_ENV, "production")
            .output().unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// The case itself, run in a child whose environment says production.
fn carried_legacy_releases_case() {
    let promoted = Uuid::from_u128(1);
    let loopback = "http://127.0.0.1:3111/legacy/{z}/{x}/{y}";
    for carried in 2..=4 {
        guard_selected_release_url(
            Uuid::from_u128(carried),
            promoted,
            "static_pmtiles",
            loopback,
        )
        .unwrap();
    }
    assert!(guard_selected_release_url(promoted, promoted, "static_pmtiles", loopback).is_err());
    guard_selected_release_url(
        promoted,
        promoted,
        "static_pmtiles",
        "https://tiles.example.com/new/{z}/{x}/{y}",
    )
    .unwrap();
    guard_selected_release_url(promoted, promoted, "dynamic_postgis", loopback).unwrap();
}
