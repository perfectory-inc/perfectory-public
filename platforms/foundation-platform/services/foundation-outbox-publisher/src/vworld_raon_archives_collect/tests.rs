//! The RAON archives' plan limits and evidence, on synthetic dataset 20991231DS99999 only (the reserved range).

use foundation_publisher_collection::provider_acquisition_plan::ProviderAcquisitionPlanJobReport;

use super::*;

fn job(file_no: &str, listed_bytes: u64) -> ProviderAcquisitionPlanJobReport {
    ProviderAcquisitionPlanJobReport {
        source_slug: "vworldkr__synthetic".to_owned(),
        provider: "vworld".to_owned(),
        acquisition_method: "raon_kupload_browser".to_owned(),
        operation: "download".to_owned(),
        source_name: "synthetic".to_owned(),
        dataset_name: "synthetic".to_owned(),
        download_ds_id: "20991231DS99999".to_owned(),
        file_no: file_no.to_owned(),
        provider_file_name: format!("synthetic_{file_no}.zip"),
        provider_file_id: format!("20991231DS99999-{file_no}"),
        source_identity_key: format!("provider_file_id=20991231DS99999-{file_no}"),
        provider_resource_id: format!("20991231DS99999:{file_no}"),
        base_ym: None,
        updated_at: Some("2026-11-01".to_owned()),
        listed_bytes,
    }
}

fn plan(jobs: Vec<ProviderAcquisitionPlanJobReport>) -> ProviderAcquisitionPlanReport {
    ProviderAcquisitionPlanReport {
        schema_version: "test",
        status: "ready",
        candidate_count: jobs.len(),
        max_files: None,
        new_bytes_budget: None,
        listed_bytes_total: jobs.iter().map(|job| job.listed_bytes).sum(),
        job_count: jobs.len(),
        jobs,
    }
}

fn result(file_no: &str, status: &str) -> Value {
    json!({"source_slug": "vworldkr__synthetic", "provider_file_id": format!("20991231DS99999-{file_no}"),
           "status": status, "bronze_object_key": format!("bronze/source=vworldkr__synthetic/{file_no}.zip"),
           "error_kind": if status == "committed" { Value::Null } else { json!("download_timeout") }})
}

#[test]
fn the_catalog_sets_the_limits_and_a_run_its_count_at_the_same_largest_file() -> anyhow::Result<()>
{
    let block = json!({"selection_archive_new_bytes_budget": 1300, "selection_archive_max_files_per_run": 13});
    let catalog = limits(&block, None)?.context("the catalog plans 13")?;
    assert_eq!(
        (catalog.max_files, catalog.new_bytes_budget),
        (Some(13), Some(1300))
    );
    let one = limits(&block, Some("1"))?.context("a run of one plans one")?;
    assert_eq!((one.max_files, one.new_bytes_budget), (Some(1), Some(100)));
    let backlog = limits(&block, Some("600"))?.context("a run of 600 plans 600")?;
    assert_eq!(backlog.new_bytes_budget, Some(60_000));
    assert!(
        limits(&block, Some("0"))?.is_none(),
        "a count of 0 plans none"
    );
    assert!(limits(&block, Some("one")).is_err());
    assert!(limits(&json!({}), None).is_err());
    let off =
        json!({"selection_archive_new_bytes_budget": 0, "selection_archive_max_files_per_run": 0});
    assert!(limits(&off, None)?.is_none(), "the catalog's 0 plans none");
    assert!(limits(&off, Some("1")).is_err(), "and no run turns it on");
    Ok(())
}

#[test]
fn a_committed_archive_succeeds_with_its_key_and_the_bytes_that_left() {
    let plan = plan(vec![job("1", 700), job("2", 300)]);
    let batch = json!({"results": [result("1", "committed"), result("2", "committed")]});
    let evidence = archive_evidence(&json!({}), &plan, 0, Some(&batch));
    let files = evidence["files"].as_array().cloned().unwrap_or_default();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["status"], "succeeded");
    assert_eq!(
        files[0]["object_key"],
        "bronze/source=vworldkr__synthetic/1.zip"
    );
    assert_eq!(files[0]["size_bytes"], 700);
    assert_eq!(
        (
            files[0]["download_ds_id"].as_str(),
            files[0]["file_no"].as_str()
        ),
        (Some("20991231DS99999"), Some("1"))
    );
}

#[test]
fn an_archive_the_batch_did_not_land_fails_and_says_why() {
    let plan = plan(vec![job("1", 700), job("2", 300), job("3", 100)]);
    let batch = json!({"results": [result("1", "committed"), result("2", "failed")]});
    let evidence = archive_evidence(&json!({}), &plan, 1, Some(&batch));
    let status = |index: usize| evidence["files"][index]["status"].clone();
    assert_eq!(
        (status(0), status(1), status(2)),
        (json!("succeeded"), json!("failed"), json!("failed"))
    );
    assert_eq!(evidence["files"][1]["error_message"], "download_timeout");
    assert_eq!(
        evidence["files"][2]["error_message"],
        "the RAON batch did not report it"
    );
    let none = archive_evidence(&json!({}), &plan, 23, None);
    assert!(
        none["files"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|file| file["status"] == "failed"
                && file["error_message"] == "the RAON batch exited 23 and wrote no summary"),
        "a batch that wrote no summary landed nothing it can show"
    );
}

#[test]
fn an_archive_bronze_holds_is_skipped_with_its_key_and_a_lacked_one_is_planned() {
    let lacked = json!({"selection_archives": [
        {"source_slug": "vworldkr__synthetic", "download_ds_id": "20991231DS99999", "file_no": "4",
         "status": "skipped_existing", "object_key": "bronze/source=vworldkr__synthetic/4.zip", "size_bytes": 9},
        {"source_slug": "vworldkr__synthetic", "download_ds_id": "20991231DS99999", "file_no": "1",
         "status": "deferred_selection_archive", "object_key": null, "size_bytes": 700},
    ]});
    let plan = plan(vec![job("1", 700)]);
    let batch = json!({"results": [result("1", "committed")]});
    let evidence = archive_evidence(&lacked, &plan, 0, Some(&batch));
    let files = evidence["files"].as_array().cloned().unwrap_or_default();
    assert_eq!(files.len(), 2, "the deferred report is the planned job's");
    assert_eq!(
        (files[0]["file_no"].as_str(), files[0]["status"].as_str()),
        (Some("4"), Some("skipped_existing"))
    );
    assert_eq!(
        (files[1]["file_no"].as_str(), files[1]["status"].as_str()),
        (Some("1"), Some("succeeded"))
    );
}

#[test]
fn each_source_says_how_many_archives_and_editions_it_lists_and_bronze_lacks() {
    let archive = |file_no: &str, base_ym: &str| {
        json!({"download_kind": "selection_archive", "download_ds_id": "20991231DS99999", "file_no": file_no,
               "base_ym": base_ym})
    };
    let inventory = json!({"jobs": [
        {"source_slug": "vworldkr__latest_only", "files": [archive("1", "2026-11"), archive("2", "2026-11")]},
        {"source_slug": "vworldkr__history", "files": [archive("3", "2026-10"), archive("4", "2026-11")]},
        {"source_slug": "vworldkr__no_archive", "files": [{"download_kind": "single_resource_file"}]},
    ]});
    let lacked = json!({"selection_archives": [
        {"source_slug": "vworldkr__history", "download_ds_id": "20991231DS99999", "file_no": "3",
         "status": "deferred_selection_archive"},
        {"source_slug": "vworldkr__history", "download_ds_id": "20991231DS99999", "file_no": "4",
         "status": "skipped_existing"},
    ]});
    let editions = archive_editions(&inventory, &lacked);
    assert_eq!(
        editions["vworldkr__latest_only"],
        json!({"listed": 2, "editions": 1, "lacking": 0})
    );
    assert_eq!(
        editions["vworldkr__history"],
        json!({"listed": 2, "editions": 2, "lacking": 1})
    );
    assert!(editions.get("vworldkr__no_archive").is_none());
}

/// W123m (a security review of #1960): the batch gets the names it reads and nothing else of the task's environment,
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
        (
            "FOUNDATION_PLATFORM_VWORLD_DATASET_SWEEP_BATCH_ENTRYPOINT",
            "/synthetic",
        ),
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
