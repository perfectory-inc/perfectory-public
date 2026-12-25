//! A pack-only lane end to end on a local store: the contract's `unit-price` lane
//! bakes its Gold panel by rule and its first publish writes the lane's first manifest. PNUs and snapshot ids sit
//! in the repository-reserved synthetic namespaces (`tools/semgrep/rules/public-repository-safety.yml`).

use std::path::PathBuf;

use anyhow::Context as _;
use serde_json::{json, Map as JsonMap, Value as JsonValue};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::bake::{self, BakeConfig};
use super::publish::{self, PublishConfig};
use super::sections::{PackProvenance, Renderer};
use super::PackCommand;
use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::by_pnu_serving_manifest::ServedManifest;
use crate::by_pnu_serving_store::ByPnuServingStore;
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::r2_layout::by_pnu;

const SNAPSHOT: &str = "999990000000000001";
const PNU_A: &str = "9999900000100000000";
const PNU_B: &str = "9999900000100010000";
/// Two buildings: a unit price document is one building of one PNU.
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
        // The resolver's columns: the PNU's own place, of its dong.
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

pub(super) struct Work {
    pub(super) root: PathBuf,
    pub(super) work: PathBuf,
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::fs::remove_dir_all(&self.work);
    }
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
        "publish-unit-price-by-pnu-section-packs",
        "rollback-unit-price-by-pnu-section-packs",
        "inspect-unit-price-by-pnu-section-packs",
        "verify-unit-price-served-against-gold",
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
        &Renderer::of(lane),
        None,
    )
    .await?;
    assert_eq!(summary.exported_row_count, 3);
    let summaries = dirs.work.join("summaries");
    std::fs::create_dir_all(&summaries)?;
    std::fs::write(summaries.join("0.json"), serde_json::to_vec(&summary)?)?;
    let gateway = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(lane.policy()?.request_path.capabilities.clone()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "unit": lane.unit(),
            "manifest_schema_versions": [1, 2, 3, 4],
        })))
        .mount(&gateway)
        .await;
    let release = dirs.work.join("release");
    super::tests::write_installed_release(&release, lane, false)?;
    let publish_config = PublishConfig {
        lane,
        output: output.clone(),
        summary_dir: Some(summaries.clone()),
        expected_gold_snapshot: SNAPSHOT.to_owned(),
        gold_record_count: Some(3),
        installed_release: release.clone(),
        change_set: None,
        numbers: None,
        editions: std::collections::BTreeMap::new(),
    };
    assert!(!store.exists(by_pnu::manifest_key(lane)?).await?);
    let state = publish::publish(&publish_config, &store, &gateway.uri()).await?;
    assert_eq!(state.document_count, 3);
    let live = ServedManifest::parse(lane, &store.read_manifest().await?.0)?;
    assert_eq!(live.unit, "unit-price-by-pnu");
    assert_eq!((live.object_count, live.base_object_count), (0, 0));
    assert_eq!(live.gold_table, "gold.unit_official_price");
    assert!(live.section_packs.is_some());

    // The live answers are held to the packs alone: the lane never had an object to read.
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
    let held = super::live::hold(&store, &live_host.uri(), &keys).await?;
    assert_eq!(held.answered, 3, "{held:?}");
    assert!(
        held.drifted.is_empty() && held.failures.is_empty(),
        "{held:?}"
    );
    Ok(())
}

#[test]
fn a_keyed_lane_takes_keys_and_a_pnu_lane_takes_pnus() -> anyhow::Result<()> {
    // A patch list and the operator's inspect name the lane's keys.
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
    let renderer = Renderer::of(lane);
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
