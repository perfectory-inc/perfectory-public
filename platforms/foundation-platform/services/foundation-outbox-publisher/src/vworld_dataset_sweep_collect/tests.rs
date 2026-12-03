//! The sweep lane's plan and files, on synthetic dataset 20991231DS99999 only (the reserved range).

use super::*;

fn file(file_no: &str, updated_at: &str) -> Value {
    json!({
        "svc_cde": "MK", "ds_id": "99999", "download_ds_id": "20991231DS99999", "file_no": file_no,
        "provider_file_name": format!("synthetic_{file_no}.zip"), "file_format": "SHP", "size_mb_label": "1",
        "size_kib": 1024, "provider_file_kind": "", "base_ym": "-", "updated_at": updated_at,
        "download_kind": "single_resource_file"
    })
}

fn inventory() -> Value {
    json!({"jobs": [{"endpoint_slug": "vworld-dataset-synthetic", "source_slug": "vworldkr__synthetic",
                     "files": [file("1", "2026-09-11"), file("2", "-")]}]})
}

#[test]
fn the_lane_collects_the_endpoints_its_job_names() -> anyhow::Result<()> {
    let catalog = json!({"endpoints": [
        {"group": "vworld_dataset", "daily_collection": "vworld_dataset_sweep", "bronze": {"source_slug": "vworldkr__a"}},
        {"group": "vworld_dataset", "daily_collection": "source_sweep", "bronze": {"source_slug": "vworldkr__b"}},
        {"group": "vworld_dataset", "bronze": {"source_slug": "vworldkr__c"}},
        {"group": "building_hub_bulk", "daily_collection": "vworld_dataset_sweep", "bronze": {"source_slug": "hubgokr__d"}}
    ]});
    assert_eq!(
        job_sources(&catalog, "vworld_dataset_sweep"),
        BTreeSet::from(["vworldkr__a".to_owned()])
    );
    Ok(())
}

#[test]
fn the_named_releases_are_a_set_and_none_is_refused() -> anyhow::Result<()> {
    assert_eq!(
        release_ids(
            " 20991231DS99999-1-20260911,20991231DS99999-1-20260911, 20991231DS99999-2-undated ,"
        )?,
        BTreeSet::from([
            "20991231DS99999-1-20260911".to_owned(),
            "20991231DS99999-2-undated".to_owned()
        ])
    );
    assert!(release_ids(" , ").is_err());
    Ok(())
}

#[test]
fn a_release_is_the_file_number_and_its_update() -> anyhow::Result<()> {
    let (cut, unlisted) = inventory_of_releases(
        &inventory(),
        &BTreeSet::from([
            "20991231DS99999-1-20260911".to_owned(),
            "20991231DS99999-1-20260601".to_owned(),
        ]),
    )?;
    // The provider replaced June's upload under the same number: that release is no longer listed.
    assert_eq!(
        unlisted,
        BTreeSet::from(["20991231DS99999-1-20260601".to_owned()])
    );
    assert_eq!(cut["jobs"][0]["files"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        releases_by_file(&cut),
        BTreeMap::from([(
            ("20991231DS99999".to_owned(), "1".to_owned()),
            "20991231DS99999-1-20260911".to_owned()
        )])
    );
    let (none, _) = inventory_of_releases(
        &inventory(),
        &BTreeSet::from(["20991231DS99999-3-undated".to_owned()]),
    )?;
    assert_eq!(none["jobs"], json!([]));
    Ok(())
}

#[test]
fn each_release_reports_its_object_and_the_ledgers_checksum() -> anyhow::Result<()> {
    let releases = BTreeSet::from([
        "20991231DS99999-1-20260911".to_owned(),
        "20991231DS99999-2-undated".to_owned(),
    ]);
    let (cut, _) = inventory_of_releases(&inventory(), &releases)?;
    let evidence = json!({"files": [{
        "source_slug": "vworldkr__synthetic", "download_ds_id": "20991231DS99999", "file_no": "1",
        "status": "succeeded", "object_key": "bronze/source=vworldkr__synthetic/k", "size_bytes": 7
    }]});
    let checksums = BTreeMap::from([(
        "bronze/source=vworldkr__synthetic/k".to_owned(),
        "a".repeat(64),
    )]);
    let (files, sources) = release_results(&cut, &evidence, &checksums, "not reported");
    assert_eq!(files["20991231DS99999-1-20260911"]["status"], "succeeded");
    assert_eq!(
        files["20991231DS99999-1-20260911"]["checksum_sha256"],
        json!("a".repeat(64))
    );
    assert_eq!(
        files["20991231DS99999-2-undated"],
        json!({"status": "failed", "error": "not reported"})
    );
    assert_eq!(sources, BTreeSet::from(["vworldkr__synthetic".to_owned()]));

    let failed = json!({"files": [{
        "source_slug": "vworldkr__synthetic", "download_ds_id": "20991231DS99999", "file_no": "2",
        "status": "provider_unavailable", "object_key": null, "size_bytes": null, "error_message": null
    }]});
    let (files, sources) = release_results(&cut, &failed, &BTreeMap::new(), "not reported");
    assert_eq!(files["20991231DS99999-2-undated"]["status"], "failed");
    assert_eq!(
        files["20991231DS99999-2-undated"]["error"],
        "provider_unavailable"
    );
    assert!(sources.is_empty());
    Ok(())
}

#[test]
fn the_lane_waits_only_for_sources_it_collects_a_file_of() -> anyhow::Result<()> {
    let mut archive = file("3", "2026-09-11");
    archive["download_kind"] = json!("selection_archive");
    let listed = json!({"jobs": [
        {"source_slug": "vworldkr__synthetic", "files": [file("1", "2026-09-11"), archive.clone()]},
        {"source_slug": "vworldkr__archives_only", "files": [archive]},
        {"source_slug": "vworldkr__empty", "files": []}
    ]});
    assert_eq!(
        collected_sources(&listed),
        BTreeSet::from(["vworldkr__synthetic".to_owned()])
    );
    Ok(())
}

#[test]
fn the_plan_names_each_release_s_endpoint_and_a_files_run_lists_only_those() {
    // W123n: every RAON file's run listed every endpoint (108 s of its 270 s, 2026-12-03); its plan now names the
    // endpoint of each release it gives, and the files run keeps the collection plan's jobs of those endpoints.
    let mut listing = inventory();
    listing["jobs"]
        .as_array_mut()
        .expect("jobs")
        .push(json!({"endpoint_slug": "vworld-dataset-other", "source_slug": "vworldkr__other", "files": []}));
    assert_eq!(
        release_endpoints(&listing, &BTreeSet::from(["20991231DS99999-1-20260911"])),
        BTreeMap::from([(
            "vworld-dataset-synthetic".to_owned(),
            vec!["20991231DS99999-1-20260911".to_owned()]
        )])
    );
    let plan = || {
        json!({"status": "planned", "job_count": 2, "jobs": [
            {"endpoint_slug": "vworld-dataset-synthetic"}, {"endpoint_slug": "vworld-dataset-other"}]})
    };
    let mut kept = plan();
    keep_endpoints(&mut kept, &BTreeSet::from(["vworld-dataset-synthetic"]));
    assert_eq!(kept["job_count"], 1);
    assert_eq!(kept["jobs"][0]["endpoint_slug"], "vworld-dataset-synthetic");
    // An endpoint the catalog no longer has: the files run lists what its plan run listed.
    let mut unknown = plan();
    keep_endpoints(&mut unknown, &BTreeSet::from(["vworld-dataset-gone"]));
    assert_eq!(unknown, plan());
}
