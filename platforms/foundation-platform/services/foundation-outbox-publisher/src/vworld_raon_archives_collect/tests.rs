//! The RAON lane's plan limits and verdict, on synthetic dataset 20991231DS99999 only (the reserved range).

use super::*;

fn plan(jobs: &[(&str, u64)]) -> Value {
    json!({
        "status": "ready", "candidate_count": 5, "job_count": jobs.len(),
        "listed_bytes_total": jobs.iter().map(|(_, bytes)| bytes).sum::<u64>(),
        "jobs": jobs.iter().map(|(id, bytes)| json!({"provider_file_id": id, "listed_bytes": bytes}))
            .collect::<Vec<_>>(),
    })
}

fn result(id: &str, status: &str) -> Value {
    json!({"source_slug": "vworldkr__synthetic", "provider_file_id": id, "status": status,
           "bronze_object_key": null, "error_kind": null})
}

#[test]
fn only_the_jobs_listing_an_archive_are_waited_for() {
    let inventory = json!({"jobs": [
        {"source_slug": "vworldkr__a", "files": [{"download_kind": "selection_archive"}]},
        {"source_slug": "vworldkr__b", "files": [{"download_kind": "single_resource_file"}]},
    ]});
    assert_eq!(
        archive_sources(&inventory),
        BTreeSet::from(["vworldkr__a".to_owned()])
    );
}

#[test]
fn the_catalog_sets_the_limits_and_an_attended_run_its_count() -> anyhow::Result<()> {
    let block = json!({"selection_archive_new_bytes_budget": 100, "selection_archive_max_files_per_run": 13});
    let catalog = limits(&block, None)?;
    assert_eq!(
        (catalog.max_files, catalog.new_bytes_budget),
        (Some(13), Some(100))
    );
    assert_eq!(limits(&block, Some("1"))?.max_files, Some(1));
    assert!(limits(&block, Some("0")).is_err());
    assert!(limits(&json!({}), None).is_err());
    Ok(())
}

#[test]
fn every_planned_archive_landed_is_changed_with_the_bytes_that_left() {
    let plan = plan(&[("20991231DS99999-1", 700), ("20991231DS99999-2", 300)]);
    let batch = json!({"committed_count": 2, "failed_count": 0, "results": [
        result("20991231DS99999-1", "committed"), result("20991231DS99999-2", "committed")]});
    let (summary, word) = verdict(&plan, 0, Some(&batch));
    assert_eq!(word, Ok("changed"));
    assert_eq!(summary["landed_bytes"], 1000);
    assert_eq!(summary["files"][0]["provider_file_id"], "20991231DS99999-1");
}

#[test]
fn a_planned_archive_that_did_not_land_fails_the_run() {
    let plan = plan(&[("20991231DS99999-1", 700), ("20991231DS99999-2", 300)]);
    let batch = json!({"committed_count": 1, "failed_count": 1, "results": [
        result("20991231DS99999-1", "committed"), result("20991231DS99999-2", "failed")]});
    let (summary, word) = verdict(&plan, 1, Some(&batch));
    assert!(word.is_err());
    assert_eq!(summary["landed_bytes"], 700);
    let (_, none) = verdict(&plan, 0, None);
    assert!(
        none.is_err(),
        "a batch that wrote no summary landed nothing it can show"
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
