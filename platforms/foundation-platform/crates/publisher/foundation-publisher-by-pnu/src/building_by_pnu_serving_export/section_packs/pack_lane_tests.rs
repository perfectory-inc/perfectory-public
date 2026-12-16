//! A pack-only lane (root ADR-0190) end to end on a local store: the contract's `unit-price` lane
//! bakes its Gold panel by rule, passes gate (가), and its first publish writes the lane's first
//! manifest, holding the latency evidence to the contract's baseline lane. PNUs and snapshot ids sit
//! in the repository-reserved synthetic namespaces (`scripts/guard/public-fixture-safety.py`).

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use serde_json::{json, Map as JsonMap, Value as JsonValue};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::bake::{self, BakeConfig};
use super::equality::{self, EqualityConfig};
use super::gate::{self, LatencyEvidence};
use super::publish::{self, PublishConfig};
use super::sections::{PackProvenance, Renderer};
use super::PackCommand;
use crate::by_pnu_gateway_contract::{section_pack_policy, ByPnuLane};
use crate::by_pnu_serving_manifest::ServedManifest;
use crate::by_pnu_serving_store::ByPnuServingStore;
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::r2_layout::by_pnu;

const SNAPSHOT: &str = "999990000000000001";
const PNU_A: &str = "9999900000100000000";
const PNU_B: &str = "9999900000100010000";
/// Two buildings: a unit price document is one building of one PNU (root ADR-0204).
const BUILDING_1: &str = "00000000-0000-0000-0000-000000000001";
const BUILDING_2: &str = "00000000-0000-0000-0000-000000000002";

fn lane() -> anyhow::Result<ByPnuLane> {
    ByPnuLane::named("unit-price")?.context("the contract names the unit-price lane")
}

fn row(pnu: &str, building: &str, price: u64) -> JsonMap<String, JsonValue> {
    let units = format!(
        r#"[{{"id":"00000000-0000-8000-8000-000000000001","official_price_history":[{{"base_date":"20250101","price_won":{price}}}]}}]"#
    );
    JsonMap::from_iter([
        ("pnu".to_owned(), json!(pnu)),
        ("building_id".to_owned(), json!(building)),
        ("units_json".to_owned(), json!(units)),
        ("row_digest".to_owned(), json!("a".repeat(64))),
        ("source_snapshot_id".to_owned(), json!("synthetic")),
        ("published_at_utc".to_owned(), json!("2099-01-01T00:00:00Z")),
        // The resolver's columns (root ADR-0646 §6.3): the PNU's own place, of its dong.
        ("place_id".to_owned(), json!(place_of(pnu))),
        ("place_unit".to_owned(), json!(&pnu[..10])),
        ("place_code_until".to_owned(), JsonValue::Null),
    ])
}

/// The synthetic place of a test PNU, named by its last 12 digits.
fn place_of(pnu: &str) -> String {
    format!("99999999-9999-5999-9999-{}", &pnu[7..])
}

/// The pack key of a PNU's document of `building`: its dong, its place, then the Gold key.
fn key_of(pnu: &str, building: &str) -> String {
    crate::r2_layout::by_pnu_packs::place_key(
        &pnu[..10],
        &place_of(pnu),
        &format!("{pnu}{building}"),
    )
}

struct Work {
    root: PathBuf,
    work: PathBuf,
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::fs::remove_dir_all(&self.work);
    }
}

/// Passing latency evidence of the equality evidence's sample, measured against `baseline`.
fn latency(
    lane: ByPnuLane,
    equality: &Path,
    baseline: Option<&str>,
    out: &Path,
) -> anyhow::Result<PathBuf> {
    let (drawn, _) = gate::read::<gate::EqualityEvidence>(equality)?;
    let policy = section_pack_policy()?;
    let size = u64::try_from(policy.cutover_gate.latency_sample_size)?;
    let timings = json!({"p50": 40.0, "p95": 90.0, "p99": 110.0, "mean": 45.0, "max": 120.0});
    let cpu = json!({"script": "preview", "from_utc": "", "to_utc": "", "requests": size,
        "cpu_p50_ms": 1.0, "cpu_p99_ms": 1.0, "statuses": {"success": size}});
    let head = json!({
        "schema_version": policy.cutover_gate.evidence_schema_version,
        "kind": gate::LATENCY_KIND,
        "lane": lane.unit(),
        "pack_generation": 1,
        "live_base_url": "https://buildings-preview.example.test",
        "preview_base_url": "https://unit-prices-preview.example.test",
        "environment": gate::PRODUCTION_ENVIRONMENT,
        "sample_size": size,
        "sample_sha256": drawn.sample_sha256,
        "answered": size, "mismatched": 0, "failed": 0,
        "live_ms": timings, "pack_ms": timings,
        "increase_p50_ms": 0.0, "increase_p95_ms": 0.0, "bound_p50_ms": 50.0, "bound_p95_ms": 50.0,
        "examples": [], "passed": true, "measured_at_utc": "2026-01-01T00:00:00Z",
    });
    let rest = json!({
        "concurrency": 8, "cold_answered": size, "warm_answered": 0,
        "worker_cpu": cpu, "availability": 1.0,
        "server_timing": {"answers": size, "total_ms": timings, "r2_ms": timings, "sources": {}, "outcomes": {}},
        "load": {"requests_per_second": 25, "duration_seconds": 600, "max_in_flight": 64,
            "sent": size, "answered": size, "shed": 0, "achieved_requests_per_second": 25.0,
            "availability": 1.0, "failures": {}, "latency_ms": timings,
            "server_timing": {"answers": 0, "total_ms": timings, "r2_ms": timings, "sources": {}, "outcomes": {}},
            "worker_cpu": cpu, "versions": {}},
        "no_gzip": {"sent": 200, "answered": 200, "identity": 200, "mismatched": 0, "not_compared": 0,
            "failures": {}, "outcomes": {}, "latency_ms": timings},
        "cold_read_paths": {gate::COLD_PATH_R2: size},
        "cold_live_read_paths": {gate::COLD_PATH_R2: size},
        "baseline_lane": baseline,
    });
    let mut value = head;
    for (key, field) in rest.as_object().context("an object")? {
        value[key] = field.clone();
    }
    let evidence: LatencyEvidence = serde_json::from_value(value)?;
    equality::write_evidence(out, &evidence)?;
    Ok(out.to_path_buf())
}

/// A fully passing latency evidence for the pack lane, with the sample size and the lane's whole
/// document count chosen: everything else holds, so the verdict turns on the sample floor alone.
fn verdict_for(sample_size: u64, lane_documents: u64) -> anyhow::Result<bool> {
    let lane = lane()?;
    let policy = section_pack_policy()?;
    let timings = json!({"p50": 40.0, "p95": 90.0, "p99": 110.0, "mean": 45.0, "max": 120.0});
    let cpu = json!({"script": "preview", "from_utc": "", "to_utc": "", "requests": sample_size,
        "cpu_p50_ms": 1.0, "cpu_p99_ms": 1.0, "statuses": {"success": sample_size}});
    // Two objects merged: one `json!` of every field overruns the macro's recursion limit.
    let head = json!({
        "schema_version": policy.cutover_gate.evidence_schema_version,
        "kind": gate::LATENCY_KIND,
        "lane": lane.unit(),
        "pack_generation": 1,
        "live_base_url": "https://baseline-preview.example.test",
        "preview_base_url": "https://pack-preview.example.test",
        "environment": gate::PRODUCTION_ENVIRONMENT,
        "sample_size": sample_size,
        "sample_sha256": "0".repeat(64),
        "answered": sample_size, "mismatched": 0, "failed": 0,
        "live_ms": timings, "pack_ms": timings,
        "increase_p50_ms": 0.0, "increase_p95_ms": 0.0, "bound_p50_ms": 50.0, "bound_p95_ms": 50.0,
        "examples": [], "passed": false, "measured_at_utc": "2026-01-01T00:00:00Z",
    });
    let rest = json!({
        "concurrency": 8, "cold_answered": sample_size, "warm_answered": 0,
        "worker_cpu": cpu, "availability": 1.0,
        "server_timing": {"answers": sample_size, "total_ms": timings, "r2_ms": timings, "sources": {}, "outcomes": {}},
        "increase_cold_ms": {"p50": 0.0, "p95": 0.0, "p99": 0.0},
        "load": {"requests_per_second": 25, "duration_seconds": 600, "max_in_flight": 64,
            "sent": sample_size, "answered": sample_size, "shed": 0,
            "achieved_requests_per_second": 25.0, "availability": 1.0, "failures": {},
            "latency_ms": timings,
            "server_timing": {"answers": 0, "total_ms": timings, "r2_ms": timings, "sources": {}, "outcomes": {}},
            "worker_cpu": cpu, "versions": {}},
        "no_gzip": {"sent": 200, "answered": 200, "identity": 200, "mismatched": 0, "not_compared": 0,
            "failures": {}, "outcomes": {}, "latency_ms": timings},
        "cold_read_paths": {gate::COLD_PATH_R2: sample_size},
        "cold_live_read_paths": {gate::COLD_PATH_R2: sample_size},
        "baseline_lane": "building",
        "lane_documents": lane_documents,
    });
    let mut value = head;
    for (key, field) in rest.as_object().context("an object")? {
        value[key] = field.clone();
    }
    let evidence: LatencyEvidence = serde_json::from_value(value)?;
    evidence.verdict()
}

#[test]
fn a_lane_smaller_than_the_target_is_floored_on_the_lane() -> anyhow::Result<()> {
    let target = u64::try_from(section_pack_policy()?.cutover_gate.latency_sample_size)?;
    let small = 4_821; // the public-auction lane, sampled whole, 2026-10-23
    assert!(
        small < target,
        "the case is only interesting below the target"
    );
    // Sampled whole (sample_size == lane_documents < target): the lane is its own floor, so it opens.
    assert!(
        verdict_for(small, small)?,
        "a whole small lane must open the gate"
    );
    // The same small sample without a known population keeps the full target: it cannot be trusted
    // to be the whole lane, so the floor still bites.
    assert!(
        !verdict_for(small, 0)?,
        "an unknown population must keep the full target"
    );
    // A small sample of a large lane is still short of the target and must not open.
    assert!(
        !verdict_for(small, target * 10)?,
        "a short sample of a large lane must not open"
    );
    // The target drawn in full opens the gate as before.
    assert!(verdict_for(target, 0)?, "the full target opens the gate");
    Ok(())
}

#[test]
fn a_contract_lane_has_every_command_and_its_names_by_rule() -> anyhow::Result<()> {
    let lane = lane()?;
    assert_eq!(lane.unit(), "unit-price-by-pnu");
    assert_eq!(
        lane.env("X"),
        "FOUNDATION_PLATFORM_UNIT_PRICE_BY_PNU_SERVING_X"
    );
    assert_eq!(
        super::sections::gold_table(lane).table_name,
        "gold.unit_official_price"
    );
    for name in [
        "plan-unit-price-by-pnu-pack-shards",
        "export-unit-price-by-pnu-section-packs",
        "verify-unit-price-by-pnu-section-pack-equality",
        "probe-unit-price-by-pnu-section-pack-latency",
        "publish-unit-price-by-pnu-section-packs",
        "inspect-unit-price-by-pnu-section-packs",
        "check-unit-price-gateway-version-health",
        "monitor-unit-price-by-pnu-serving",
        "show-unit-price-by-pnu-serving-state",
    ] {
        assert_eq!(
            PackCommand::parse(name).map(|command| command.lane),
            Some(lane),
            "{name}"
        );
    }
    assert_eq!(
        PackCommand::parse("export-building-by-pnu-section-packs").map(|c| c.lane),
        Some(ByPnuLane::Building)
    );
    assert!(PackCommand::parse("export-nothing-by-pnu-section-packs").is_none());
    Ok(())
}

#[tokio::test]
async fn a_pack_only_lane_is_cut_over_without_objects() -> anyhow::Result<()> {
    let lane = lane()?;
    let id = uuid::Uuid::now_v7();
    let dirs = Work {
        root: std::env::temp_dir().join(format!("foundation-platform-pack-lane-{id}")),
        work: std::env::temp_dir().join(format!("foundation-platform-pack-lane-work-{id}")),
    };
    std::fs::create_dir_all(&dirs.root)?;
    std::fs::create_dir_all(&dirs.work)?;
    let output = ProfileStoreConfig::Local {
        root: dirs.root.clone(),
    };
    let store = ByPnuServingStore::open(lane, &output)?;
    // PNU A holds two buildings: two documents under one PNU, each its own key.
    let rows = vec![
        row(PNU_A, BUILDING_1, 100),
        row(PNU_A, BUILDING_2, 150),
        row(PNU_B, BUILDING_1, 200),
    ];
    let keys = [
        key_of(PNU_A, BUILDING_1),
        key_of(PNU_A, BUILDING_2),
        key_of(PNU_B, BUILDING_1),
    ];
    let config = BakeConfig {
        lane,
        output: output.clone(),
        generation: Some(1),
        sections: lane.section_packs()?.sections.clone(),
        patch: None,
        upserts: None,
        pnu_prefix: None,
        expected_gold_snapshot: None,
        max_concurrency: 4,
        summary_path: dirs.work.join("unused.json"),
        sample_candidates_per_million: None,
        progress: None,
    };
    let provenance = PackProvenance {
        table: "gold.unit_official_price".to_owned(),
        iceberg_snapshot_id: SNAPSHOT.to_owned(),
        metadata_location: "s3://fixture/metadata.json".to_owned(),
        manifest_list_location: "s3://fixture/manifest.avro".to_owned(),
    };
    let summary = bake::bake(
        &config,
        &store,
        &provenance,
        &rows,
        &std::collections::BTreeMap::new(),
        &Renderer::load(lane).await?,
        None,
    )
    .await?;
    assert_eq!(summary.exported_row_count, 3);
    let summaries = dirs.work.join("summaries");
    std::fs::create_dir_all(&summaries)?;
    std::fs::write(summaries.join("0.json"), serde_json::to_vec(&summary)?)?;
    let equality_config = EqualityConfig {
        lane,
        summary_dir: summaries.clone(),
        generation: 1,
        expected_documents: 3,
        evidence_path: dirs.work.join("equality.json"),
    };
    let evidence = equality::verify(&equality_config)?;
    assert!(evidence.passed);
    equality::write_evidence(&equality_config.evidence_path, &evidence)?;

    let gateway = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(lane.policy()?.request_path.capabilities.clone()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "unit": lane.unit(),
            "manifest_schema_versions": [1, 2, 3, 4],
            // The deployed Worker reads every major the registry lists (root ADR-0336).
            "document_schemas": crate::schema_registry::document_schemas(lane.name())?,
        })))
        .mount(&gateway)
        .await;
    let jobs = dirs.work.join("jobs.v1.json");
    let wanted = &lane.section_packs()?.scheduled_bake;
    std::fs::write(
        &jobs,
        serde_json::to_vec(
            &json!({"jobs": [{"id": wanted.job, "capabilities": [wanted.capability]}]}),
        )?,
    )?;
    let publish_config = |latency: PathBuf| PublishConfig {
        lane,
        output: output.clone(),
        summary_dir: Some(summaries.clone()),
        expected_gold_snapshot: SNAPSHOT.to_owned(),
        gold_record_count: Some(3),
        installed_jobs: jobs.clone(),
        equality_evidence: Some(equality_config.evidence_path.clone()),
        latency_evidence: Some(latency),
        change_set: None,
    };
    assert!(!store.exists(by_pnu::manifest_key(lane)?).await?);

    // Evidence measured against the lane's own (absent) object path is not this lane's gate.
    let own = latency(
        lane,
        &equality_config.evidence_path,
        None,
        &dirs.work.join("own.json"),
    )?;
    assert!(
        publish::publish(&publish_config(own), &store, &gateway.uri())
            .await
            .is_err()
    );
    assert!(!store.exists(by_pnu::manifest_key(lane)?).await?);

    let against = latency(
        lane,
        &equality_config.evidence_path,
        Some("building"),
        &dirs.work.join("baseline.json"),
    )?;
    // Its own p95 is also held to the contract's absolute bound: a slow baseline read cannot hide
    // a slow lane inside the increase bound. The bound is the Worker's own time (root ADR-0463):
    // a client tail of the network's alone passes.
    let (mut slow, _) = gate::read::<LatencyEvidence>(&against)?;
    assert!(slow.verdict()?);
    let bound = lane
        .pack_lane()
        .context("a pack-only lane")?
        .latency_p95_max_ms;
    slow.live_ms.p95 = bound + 100.0;
    slow.pack_ms.p95 = bound + 100.0;
    assert!(slow.verdict()?, "a client tail failed the Worker's bound");
    // Its CPU p99 is the load phase's: the paired window also holds the baseline's reads (ADR-0466).
    let cpu_bound = section_pack_policy()?.cutover_gate.worker_cpu_p99_max_ms;
    let mut costly = slow.clone();
    if let Some(cpu) = costly.worker_cpu.as_mut() {
        cpu.cpu_p99_ms = cpu_bound + 1.0;
    }
    assert!(
        costly.verdict()?,
        "the baseline's CPU in the paired window failed the lane"
    );
    if let Some(cpu) = costly
        .load
        .as_mut()
        .and_then(|load| load.worker_cpu.as_mut())
    {
        cpu.cpu_p99_ms = cpu_bound + 1.0;
    }
    assert!(!costly.verdict()?, "a pack path over the CPU bound passed");
    slow.server_timing.total_ms.p95 = bound + 100.0;
    assert!(!slow.verdict()?);
    slow.lane = ByPnuLane::Building.unit().to_owned();
    assert!(
        slow.verdict()?,
        "a lane with an object path is held to the increase alone"
    );

    let state = publish::publish(&publish_config(against), &store, &gateway.uri()).await?;
    assert_eq!(state.document_count, 3);
    let live = ServedManifest::parse(lane, &store.read_manifest().await?.0)?;
    assert_eq!(live.unit, "unit-price-by-pnu");
    assert_eq!((live.object_count, live.base_object_count), (0, 0));
    assert_eq!(live.gold_table, "gold.unit_official_price");
    assert!(live.section_packs.is_some());

    // Once cut over, the hourly monitor holds the live answers to the packs alone: the lane never
    // had an object to read.
    let live_host = MockServer::start().await;
    let prefix = lane.policy()?.request_path.prefix.clone();
    for key in &keys {
        let inspected = super::inspect::inspect(&store, key, None).await?;
        Mock::given(method("GET"))
            .and(path(format!(
                "{prefix}{}",
                crate::r2_layout::by_pnu_packs::request_path_of(key)
            )))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_bytes(serde_json::to_vec(&inspected["document"])?),
            )
            .mount(&live_host)
            .await;
    }
    let report = super::monitor::check_at(
        &store,
        &live_host.uri(),
        &keys,
        3000.0,
        &super::monitor::Target::Served,
    )
    .await?;
    assert!(report.passed, "{report:?}");
    // The monitor's PNUs are the first of the sample the lane still serves (root ADR-0437): a key
    // its packs hold no document for is passed over, not held to a 404 or counted short.
    let absent = (0..10)
        .map(|digit| format!("{}{digit}", &keys[0][..keys[0].len() - 1]))
        .find(|key| !keys.contains(key))
        .context("a key the packs do not hold")?;
    let sample = [vec![absent], keys.to_vec()].concat();
    let chosen =
        super::monitor::served_sample(&store, sample, 2, &super::monitor::Target::Served).await?;
    assert_eq!(chosen, keys[..2].to_vec());
    // And a live answer that is not the packs' document is a breach.
    let drifted = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"units": []})))
        .mount(&drifted)
        .await;
    let report = super::monitor::check_at(
        &store,
        &drifted.uri(),
        &keys,
        3000.0,
        &super::monitor::Target::Served,
    )
    .await?;
    assert!(!report.passed);
    assert_eq!(report.drifted_from_served.len(), 3);
    Ok(())
}

#[test]
fn a_keyed_lane_takes_keys_and_a_pnu_lane_takes_pnus() -> anyhow::Result<()> {
    // Root ADR-0204: a patch list and the operator's inspect name the lane's keys.
    use crate::r2_layout::by_pnu::check_key;
    let lane = lane()?;
    check_key(lane, &format!("{PNU_A}{BUILDING_1}"))?;
    assert!(check_key(lane, PNU_A).is_err(), "a bare PNU");
    assert!(
        check_key(lane, &format!("{PNU_A}x")).is_err(),
        "a suffix outside the pattern"
    );
    assert!(
        check_key(lane, &format!("{PNU_A}/{BUILDING_1}")).is_err(),
        "the request path form"
    );
    check_key(ByPnuLane::Parcel, PNU_A)?;
    assert!(check_key(ByPnuLane::Parcel, &format!("{PNU_A}{BUILDING_1}")).is_err());
    Ok(())
}

/// 2026-10-30: the unit-price lane's first patch (283 upserts, 176 deletes, each `<pnu><building_id>`)
/// was scanned by bare PNU, kept no row, and refused every upsert as absent from the Gold snapshot,
/// six times a run. The scan matches the change set by key, the nil building id of the units linked
/// to no building included, and a key the snapshot contradicts is a refusal no retry repeats.
#[tokio::test]
async fn unit_price_patch_scan_keeps_the_change_set_by_key_2026_10_30() -> anyhow::Result<()> {
    use std::collections::BTreeSet;

    use crate::building_by_pnu_serving_export::select_rows_by;
    use crate::by_pnu_serving_patch_export::{refuse_live_deletes, PatchTarget};
    use foundation_publisher_core::refusal::is_refused;

    const NIL: &str = "00000000-0000-0000-0000-000000000000";
    let lane = lane()?;
    let renderer = Renderer::load(lane).await?;
    let key = |pnu: &str, building: &str| format!("{pnu}{building}");
    let upserts = BTreeSet::from([key(PNU_A, BUILDING_1), key(PNU_A, NIL)]);
    let patch = PatchTarget {
        patch: 1,
        deleted: BTreeSet::from([key(PNU_B, BUILDING_2)]),
    };
    let config = BakeConfig {
        lane,
        output: ProfileStoreConfig::Local {
            root: std::env::temp_dir(),
        },
        generation: None,
        sections: lane.section_packs()?.sections.clone(),
        patch: Some(patch.clone()),
        upserts: Some(upserts.clone()),
        pnu_prefix: None,
        expected_gold_snapshot: None,
        max_concurrency: 1,
        summary_path: PathBuf::from("unused.json"),
        sample_candidates_per_million: None,
        progress: None,
    };
    let gold = [
        row(PNU_A, BUILDING_1, 1),
        row(PNU_A, NIL, 2),
        row(PNU_A, BUILDING_2, 3),
        row(PNU_B, BUILDING_1, 4),
    ];
    let kept = gold
        .iter()
        .filter(|row| bake::scan_keeps(&config, &renderer, None, row))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(kept.len(), 2, "the scan keeps the upserts' rows, by key");
    let selected = select_rows_by(&kept, Some(&upserts), None, |row| renderer.key(row))?;
    assert_eq!(selected.len(), 2);

    // A key the snapshot does not hold, and a delete it still holds: refusals, not retried.
    let missing = BTreeSet::from([key(PNU_B, NIL)]);
    let absent = select_rows_by(&kept, Some(&missing), None, |row| renderer.key(row))
        .err()
        .context("a key absent from the snapshot is refused")?;
    assert!(is_refused(&absent));
    let held = row(PNU_B, BUILDING_2, 5);
    assert!(bake::scan_keeps(&config, &renderer, None, &held));
    let held_key = renderer.key(&held)?;
    let live = refuse_live_deletes(Some(&patch), [held_key.as_str()].into_iter())
        .err()
        .context("a delete the snapshot holds is refused")?;
    assert!(is_refused(&live));
    Ok(())
}
