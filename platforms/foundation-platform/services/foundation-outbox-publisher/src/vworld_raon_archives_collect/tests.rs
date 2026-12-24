//! What the RAON batch is given and what its answers mean, on synthetic dataset 20991231DS99999 only (the reserved range).

use chrono::NaiveDate;
use collect::{mode::releases::Listed, sources, spec::Spec};

use super::*;

fn file(number: &str) -> Listed {
    Listed {
        id: format!("20991231DS99999-{number}"),
        name: format!("synthetic_{number}.zip"),
        uploaded: NaiveDate::from_ymd_opt(2099, 12, 31),
        edition: "2099-12".to_owned(),
        bytes: 600,
        by_agent: true,
        once: false,
    }
}

fn spec() -> Spec {
    sources::named("vworld-dataset").unwrap().0
}

fn named<'a>(spec: &'a Spec, files: &'a [Listed]) -> Vec<Named<'a>> {
    let dataset = &spec.datasets["land_use_plan"];
    files
        .iter()
        .map(|file| Named {
            spec,
            dataset,
            file,
        })
        .collect()
}

/// The worker's test reads this same file through `raon_batch.load_selection`, so a field renamed on either side fails
/// a test.
#[test]
fn the_selection_is_the_shape_the_raon_batch_reads() {
    let (spec, files) = (spec(), [file("9001")]);
    let handoff: Value = serde_json::from_str(include_str!(
        "../../../foundation-provider-acquisition-worker/tests/fixtures/raon-selection.json"
    ))
    .unwrap();
    assert_eq!(selection(&named(&spec, &files)).unwrap(), handoff);
    let undated = [Listed {
        uploaded: None,
        edition: "-".to_owned(),
        ..file("9001")
    }];
    let job = &selection(&named(&spec, &undated)).unwrap()["jobs"][0];
    assert!(job["base_ym"].is_null() && job["updated_at"].is_null());
}

#[test]
fn a_file_the_batch_committed_landed_and_any_other_says_why_not() {
    let (spec, files) = (spec(), [file("1"), file("2"), file("3")]);
    let files = named(&spec, &files);
    let batch = json!({"results": [
        {"provider_file_id": "20991231DS99999-1", "status": "committed", "checksum_sha256": "a".repeat(64)},
        {"provider_file_id": "20991231DS99999-2", "status": "failed", "error_kind": "download_timeout"},
    ]});
    let why = |text: &str| Err(text.to_owned());
    assert_eq!(
        outcomes(&files, 2, Some(&batch)),
        Received::from([
            ("20991231DS99999-1-20991231".to_owned(), Ok("a".repeat(64))),
            (
                "20991231DS99999-2-20991231".to_owned(),
                why("download_timeout")
            ),
            (
                "20991231DS99999-3-20991231".to_owned(),
                why("the RAON batch did not report it")
            ),
        ])
    );
    assert!(
        outcomes(&files, 23, None)
            .values()
            .all(|outcome| *outcome == why("the RAON batch exited 23 and wrote no summary")),
        "a batch that wrote no summary landed nothing it can show"
    );
}

/// The batch gets the names it reads and nothing else of the task's environment,
/// neither Pipes' bootstrap (a child's outcome line would end this command's session), nor the lane's reader pair or
/// `{PREFIX}_*` settings, nor ECS's other variables.
#[test]
fn the_batch_environment_is_its_allowlist_only() {
    let parent = [
        ("PATH", "/usr/bin"),
        ("DATABASE_URL", "postgres://synthetic"),
        (
            "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
            "/v2/credentials/synthetic",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_READER_ACCESS_KEY_ID,
            "synthetic",
        ),
        ("FOUNDATION_PLATFORM_COLLECT_BATCH_ENTRYPOINT", "/synthetic"),
        (
            "ECS_CONTAINER_METADATA_URI_V4",
            "http://169.254.170.2/v4/synthetic",
        ),
        ("DAGSTER_PIPES_CONTEXT", "synthetic"),
        ("DAGSTER_PIPES_MESSAGES", "synthetic"),
    ]
    .map(|(name, value)| {
        (
            std::ffi::OsString::from(name),
            std::ffi::OsString::from(value),
        )
    });
    let passed: Vec<String> = batch_environment(parent)
        .unwrap()
        .into_iter()
        .map(|(name, _)| name.into_string().unwrap())
        .collect();
    assert_eq!(
        passed,
        [
            "PATH",
            "DATABASE_URL",
            "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI"
        ]
    );
    let names = batch_environment_names().unwrap();
    for name in foundation_publisher_core::pipes::BOOTSTRAP_ENV {
        assert!(!names.contains(&name), "{name} reaches the batch");
    }
    assert!(
        names
            .iter()
            .all(|name| !name.starts_with(&format!("{PREFIX}_")) && !name.contains("_READER_")),
        "{names:?}"
    );
}

/// The batch as `run_batch` starts it: a child whose environment holds only allowlisted names (and what its shell
/// sets), whatever this test process's own environment holds (cargo's `CARGO_*`, for one).
#[cfg(unix)]
#[tokio::test]
async fn the_batch_child_sees_only_the_allowlist() {
    use std::os::unix::fs::PermissionsExt;

    let parent: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .collect();
    let names = batch_environment_names().unwrap();
    assert!(
        parent.iter().any(|name| !names.contains(&name.as_str())),
        "the test process must hold a name the batch may not get"
    );
    let root = std::env::temp_dir().join(format!(
        "raon-batch-env-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let entrypoint = root.join("batch.sh");
    std::fs::write(
        &entrypoint,
        "#!/bin/sh\nenv -0 > \"$PROVIDER_ACQUISITION_OUTPUT_ROOT/env\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&entrypoint, std::fs::Permissions::from_mode(0o755)).unwrap();
    let exit = run_batch(
        &entrypoint,
        &root.join("plan.json"),
        &root,
        "raon-synthetic",
    )
    .await
    .unwrap();
    assert_eq!(exit, 0);
    let seen = std::fs::read(root.join("env")).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    let ours = [
        "BATCH_ID",
        "PROVIDER_ACQUISITION_SELECTION_JSON",
        "PROVIDER_ACQUISITION_OUTPUT_ROOT",
    ];
    let shells = ["PWD", "OLDPWD", "SHLVL", "_"];
    for entry in seen
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let entry = String::from_utf8_lossy(entry);
        let name = entry
            .split_once('=')
            .map_or(entry.as_ref(), |(name, _)| name);
        assert!(
            names.contains(&name) || ours.contains(&name) || shells.contains(&name),
            "{name} reached the batch"
        );
    }
}
