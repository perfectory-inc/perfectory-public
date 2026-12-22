//! The rollback lever of a pack lane is its previous pack state: the previous
//! generation, or the live generation without its newest pack patch.

use anyhow::Context as _;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::{
    changed_row, empty_row, joined, key_of, live_answering, object, pack_provenance, spark_row,
    write_change_set, Lane, NEXT_SNAPSHOT, PNU_A, PNU_B, SNAPSHOT,
};
use crate::building_by_pnu_serving_export::section_packs::bake::{self, BakeConfig};
use crate::building_by_pnu_serving_export::section_packs::equality::{self, EqualityConfig};
use crate::building_by_pnu_serving_export::section_packs::pack_lane_tests::{latency, Work};
use crate::building_by_pnu_serving_export::section_packs::publish::{self, PublishConfig};
use crate::building_by_pnu_serving_export::section_packs::sections::{PackProvenance, Renderer};
use crate::building_by_pnu_serving_export::section_packs::{inspect, monitor, sections};
use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::by_pnu_serving_manifest_publish::previous_generation::PREVIOUS_PACK_STATE;
use crate::by_pnu_serving_manifest_publish::{
    check_rollback, document_schema_version, roll_back, RollbackConfig, RELEASE,
};
use crate::by_pnu_serving_state::read_state;
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;

/// Why the tests roll back; the hold names it.
const REASON: &str = "documents of a bad bake";

fn generations(
    lane_state: Option<&crate::by_pnu_section_pack_manifest::SectionPacksState>,
) -> Vec<u64> {
    lane_state
        .map(|packs| {
            packs
                .sections
                .iter()
                .map(|section| section.generation)
                .collect()
        })
        .unwrap_or_default()
}

/// Generation 1 cut over, generation 2 published over it; then the lane steps back to 1, which a
/// preview reads whole first, a dry run names without writing, and the retention window bounds.
#[tokio::test]
async fn a_rollback_serves_the_previous_pack_generation_while_it_is_kept() -> anyhow::Result<()> {
    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let lane = Lane::serving_objects("rollback-generation", &rows).await?;
    lane.cut_over(&rows).await?;
    let changed = vec![changed_row()?, empty_row(PNU_B)];
    let documents = vec![sections::DOCUMENTS.to_owned()];
    let rebaked = lane
        .bake_sections(&changed, SNAPSHOT, None, &documents, 2)
        .await?;
    lane.publish(lane.summaries("rebake", &[&rebaked])?, SNAPSHOT, None, None)
        .await?;
    assert_eq!(
        generations(lane.live().await?.section_packs.as_ref()),
        vec![2]
    );
    assert_eq!(
        joined(lane.answer(PNU_A).await?)?,
        object(&changed[0], SNAPSHOT)?
    );

    // The rehearsal's read: a preview serving generation 1 is held to generation 1's packs, not to
    // what the lane serves now.
    // A pack lane is read by its pack keys.
    let pnus = vec![key_of(PNU_A), key_of(PNU_B)];
    let previous = live_answering(&rows, 200, 0, |body| body).await?;
    let held = monitor::check_at(
        &lane.store,
        &previous.uri(),
        &pnus,
        3_000.0,
        &monitor::Target::Generation(1),
    )
    .await?;
    assert!(held.passed, "{held:?}");
    let against_live = monitor::check_at(
        &lane.store,
        &previous.uri(),
        &pnus,
        3_000.0,
        &monitor::Target::Served,
    )
    .await?;
    assert_eq!(against_live.drifted_from_served, vec![key_of(PNU_A)]);

    let config = |dry_run| RollbackConfig {
        output: lane.output(),
        target: PREVIOUS_PACK_STATE.to_owned(),
        reason: REASON.to_owned(),
        dry_run,
        gateway_base_url: lane.gateway.uri(),
    };
    // The dry run names generation 1 and writes nothing.
    let (key, manifest) = check_rollback(&config(true), &lane.store).await?;
    assert!(key.contains("history"), "{key}");
    assert_eq!(generations(manifest.section_packs.as_ref()), vec![1]);
    assert_eq!(
        generations(lane.live().await?.section_packs.as_ref()),
        vec![2]
    );

    // Past the retention window generation 1 is gone: the step back is refused, never served half.
    let kept = lane.pack_keys(sections::DOCUMENTS, 1, None);
    assert!(!kept.is_empty());
    let saved = kept
        .iter()
        .map(|path| Ok((path.clone(), std::fs::read(path)?)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    for (path, _) in &saved {
        std::fs::remove_file(path)?;
    }
    let refused = check_rollback(&config(true), &lane.store)
        .await
        .err()
        .context("a deleted generation was offered")?;
    assert!(
        format!("{refused:#}").contains("the way back is a bake from Gold"),
        "{refused:#}"
    );
    for (path, bytes) in &saved {
        std::fs::write(path, bytes)?;
    }

    // The rollback: generation 1 is served again.
    roll_back(&config(false), &lane.store).await?;
    assert_eq!(
        generations(lane.live().await?.section_packs.as_ref()),
        vec![1]
    );
    assert_eq!(
        joined(lane.answer(PNU_A).await?)?,
        object(&rows[0], SNAPSHOT)?
    );
    Ok(())
}

/// Writes `format` as the pack format of the manifest under `key`.
fn say_format(lane: &Lane, key: &str, format: u16) -> anyhow::Result<()> {
    let path = lane.root.join(key);
    let mut manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    if manifest["section_packs"].is_object() {
        manifest["section_packs"]["format_version"] = json!(format);
    }
    std::fs::write(path, serde_json::to_vec(&manifest)?)?;
    Ok(())
}

/// The lane's gateway says it reads packs of `format`.
async fn serve_format(lane: &Lane, format: u16) -> anyhow::Result<()> {
    lane.gateway.reset().await;
    Mock::given(method("GET"))
        .and(path(
            super::LANE.policy()?.request_path.capabilities.clone(),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "unit": super::LANE.unit(),
            "manifest_schema_versions": [2, 3, 4],
            "pack_format_version": format,
            "document_schema_versions": null,
        })))
        .mount(&lane.gateway)
        .await;
    Ok(())
}

/// A rollback holds its lane: a bake of a newer Gold publishes nothing over it, saying why, until the
/// release, and the next publish then goes through.
#[tokio::test]
async fn a_rolled_back_lane_publishes_nothing_until_it_is_released() -> anyhow::Result<()> {
    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let lane = Lane::serving_objects("rollback-hold", &rows).await?;
    lane.cut_over(&rows).await?;
    let changed = vec![changed_row()?, empty_row(PNU_B)];
    let documents = vec![sections::DOCUMENTS.to_owned()];
    let rebaked = lane
        .bake_sections(&changed, SNAPSHOT, None, &documents, 2)
        .await?;
    lane.publish(lane.summaries("rebake", &[&rebaked])?, SNAPSHOT, None, None)
        .await?;
    let config = |target: &str| RollbackConfig {
        output: lane.output(),
        target: target.to_owned(),
        reason: REASON.to_owned(),
        dry_run: false,
        gateway_base_url: lane.gateway.uri(),
    };
    assert!(
        roll_back(&config(RELEASE), &lane.store).await.is_err(),
        "a lane nothing holds was released"
    );
    roll_back(&config(PREVIOUS_PACK_STATE), &lane.store).await?;
    let held = lane.live().await?;
    assert_eq!(generations(held.section_packs.as_ref()), vec![1]);
    assert_eq!(held.hold.context("no hold")?.reason, REASON);
    // The bake asks this before it bakes anything.
    let state =
        serde_json::to_value(read_state(&lane.store, Some(NEXT_SNAPSHOT.to_owned())).await?)?;
    let why = state["held"].as_str().context("the state names no hold")?;
    assert!(why.contains(REASON), "{why}");

    // The input changes, and a bake that began before the rollback comes to its publish.
    let newer = lane
        .bake_sections(&changed, NEXT_SNAPSHOT, None, &documents, 3)
        .await?;
    let summaries = lane.summaries("newer", &[&newer])?;
    let (before, _) = lane.store.read_manifest().await?;
    let refused = lane
        .publish(summaries.clone(), NEXT_SNAPSHOT, None, None)
        .await
        .err()
        .context("a held lane was published")?;
    assert!(format!("{refused:#}").contains(REASON), "{refused:#}");
    assert_eq!(lane.store.read_manifest().await?.0, before);

    roll_back(&config(RELEASE), &lane.store).await?;
    let released = lane.live().await?;
    assert_eq!(released.hold, None);
    assert_eq!(generations(released.section_packs.as_ref()), vec![1]);
    lane.publish(summaries, NEXT_SNAPSHOT, None, None).await?;
    let published = lane.live().await?;
    assert_eq!(generations(published.section_packs.as_ref()), vec![3]);
    assert_eq!(published.hold, None);
    Ok(())
}

/// A rollback that lands while a bake publishes: the bake read the manifest before it and loses the
/// write, so one generation is served and it is the one rolled back to.
#[tokio::test]
async fn a_publish_that_read_the_manifest_before_a_rollback_loses_to_it() -> anyhow::Result<()> {
    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let lane = Lane::serving_objects("rollback-race", &rows).await?;
    lane.cut_over(&rows).await?;
    let documents = vec![sections::DOCUMENTS.to_owned()];
    let rebaked = lane
        .bake_sections(&rows, SNAPSHOT, None, &documents, 2)
        .await?;
    lane.publish(lane.summaries("rebake", &[&rebaked])?, SNAPSHOT, None, None)
        .await?;
    let newer = lane
        .bake_sections(&rows, NEXT_SNAPSHOT, None, &documents, 3)
        .await?;
    let config = RollbackConfig {
        output: lane.output(),
        target: PREVIOUS_PACK_STATE.to_owned(),
        reason: REASON.to_owned(),
        dry_run: true,
        gateway_base_url: lane.gateway.uri(),
    };
    let rolled_back = check_rollback(&config, &lane.store)
        .await?
        .1
        .restored_bytes()?;
    let manifest = lane
        .root
        .join(crate::r2_layout::by_pnu::manifest_key(super::LANE)?);
    let body = rolled_back.clone();
    let store = lane.store.clone().with_race_before_manifest_write(move || {
        let _ = std::fs::write(&manifest, &body);
    });
    let refused = publish::publish(
        &PublishConfig {
            lane: super::LANE,
            output: lane.output(),
            summary_dir: Some(lane.summaries("newer", &[&newer])?),
            expected_gold_snapshot: NEXT_SNAPSHOT.to_owned(),
            gold_record_count: Some(2),
            installed_release: lane.release.clone(),
            equality_evidence: None,
            latency_evidence: None,
            change_set: None,
        },
        &store,
        &lane.gateway.uri(),
    )
    .await
    .err()
    .context("a bake published over the rollback")?;
    assert!(
        format!("{refused:#}").contains("changed while this publish ran"),
        "{refused:#}"
    );
    assert_eq!(lane.store.read_manifest().await?.0, rolled_back);
    Ok(())
}

/// After a change of format the previous pack state is what the deployed gateway reads: the older
/// generation under the old one, the live generation without its newest patch under the new one. The
/// state a rollback takes away is never the one a gateway falls back to.
#[tokio::test]
async fn the_previous_state_past_a_format_change_is_one_the_gateway_reads() -> anyhow::Result<()> {
    use crate::r2_layout::by_pnu;

    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let lane = Lane::serving_objects("rollback-readable", &rows).await?;
    lane.cut_over(&rows).await?;
    let documents = vec![sections::DOCUMENTS.to_owned()];
    let rebaked = lane
        .bake_sections(&rows, SNAPSHOT, None, &documents, 2)
        .await?;
    lane.publish(lane.summaries("rebake", &[&rebaked])?, SNAPSHOT, None, None)
        .await?;
    let contract = crate::by_pnu_gateway_contract::section_pack_policy()?.format_version;
    for key in lane
        .store
        .list_all(&by_pnu::manifest_history_prefix(super::LANE)?)
        .await?
    {
        say_format(&lane, &key, contract - 1)?;
    }
    let changed = changed_row()?;
    let patch = lane
        .bake_sections(
            std::slice::from_ref(&changed),
            NEXT_SNAPSHOT,
            Some((1, &[PNU_A], &[])),
            &documents,
            2,
        )
        .await?;
    let change_set = write_change_set(
        &lane.work,
        (SNAPSHOT, NEXT_SNAPSHOT),
        (0, 1, 0),
        &[PNU_A],
        &[],
    )?;
    lane.publish_with(
        Some(lane.summaries("patch", &[&patch])?),
        NEXT_SNAPSHOT,
        2,
        None,
        Some(change_set),
    )
    .await?;
    let config = |dry_run| RollbackConfig {
        output: lane.output(),
        target: PREVIOUS_PACK_STATE.to_owned(),
        reason: REASON.to_owned(),
        dry_run,
        gateway_base_url: lane.gateway.uri(),
    };
    for (reads, expected) in [(contract - 1, (vec![1], 0)), (contract, (vec![2], 0))] {
        serve_format(&lane, reads).await?;
        let back = check_rollback(&config(true), &lane.store)
            .await?
            .1
            .section_packs
            .context("packs")?;
        assert_eq!((generations(Some(&back)), back.patches.len()), expected);
    }

    serve_format(&lane, contract - 1).await?;
    roll_back(&config(false), &lane.store).await?;
    assert_eq!(
        generations(lane.live().await?.section_packs.as_ref()),
        vec![1]
    );
    assert!(
        !lane
            .store
            .exists(&by_pnu::manifest_before_change_key(super::LANE)?)
            .await?,
        "the rolled-back state was kept as the state before the change"
    );
    Ok(())
}

/// A new pack format keeps its way back. Two states of the earlier format step back without asking
/// anyone, whatever format the contract bakes next; a step back over the change goes only to a
/// gateway that says it reads the earlier format.
#[tokio::test]
async fn a_rollback_over_a_pack_format_change_asks_the_gateway_first() -> anyhow::Result<()> {
    use crate::r2_layout::by_pnu;

    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let lane = Lane::serving_objects("rollback-format", &rows).await?;
    lane.cut_over(&rows).await?;
    let documents = vec![sections::DOCUMENTS.to_owned()];
    let rebaked = lane
        .bake_sections(&rows, SNAPSHOT, None, &documents, 2)
        .await?;
    lane.publish(lane.summaries("rebake", &[&rebaked])?, SNAPSHOT, None, None)
        .await?;
    let contract = crate::by_pnu_gateway_contract::section_pack_policy()?.format_version;
    let earlier = contract - 1;
    let live = by_pnu::manifest_key(super::LANE)?;
    for key in lane
        .store
        .list_all(&by_pnu::manifest_history_prefix(super::LANE)?)
        .await?
    {
        say_format(&lane, &key, earlier)?;
    }
    let config = RollbackConfig {
        output: lane.output(),
        target: PREVIOUS_PACK_STATE.to_owned(),
        reason: REASON.to_owned(),
        dry_run: false,
        gateway_base_url: lane.gateway.uri(),
    };

    // Nothing answers: the gateway reads what it serves, and both states are of that format.
    lane.gateway.reset().await;
    say_format(&lane, live, earlier)?;
    let (_, manifest) = check_rollback(&config, &lane.store).await?;
    manifest.restored_bytes()?;
    assert_eq!(generations(manifest.section_packs.as_ref()), vec![1]);

    // The live state is of the new format: a gateway of the new format would answer 503 for the old.
    say_format(&lane, live, contract)?;
    for (reads, accepted) in [(contract, false), (earlier, true)] {
        serve_format(&lane, reads).await?;
        let rolled = roll_back(&config, &lane.store).await;
        assert_eq!(rolled.is_ok(), accepted, "{:?}", rolled.err());
    }
    let served = lane.live().await?.section_packs.context("packs")?;
    assert_eq!(
        (generations(Some(&served)), served.format_version),
        (vec![1], earlier)
    );
    Ok(())
}

/// A lane that has only ever had one pack generation (the building lane, 2026-10-18): its previous
/// pack state is that generation without its newest patch, which the preview serves as the base.
#[tokio::test]
async fn a_lane_of_one_generation_rolls_back_its_newest_pack_patch() -> anyhow::Result<()> {
    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let lane = Lane::serving_objects("rollback-patch", &rows).await?;
    lane.cut_over(&rows).await?;
    let changed = changed_row()?;
    let patch = lane
        .bake(
            std::slice::from_ref(&changed),
            NEXT_SNAPSHOT,
            Some((1, &[PNU_A], &[])),
        )
        .await?;
    let change_set = write_change_set(
        &lane.work,
        (SNAPSHOT, NEXT_SNAPSHOT),
        (0, 1, 0),
        &[PNU_A],
        &[],
    )?;
    lane.publish_with(
        Some(lane.summaries("patch", &[&patch])?),
        NEXT_SNAPSHOT,
        2,
        None,
        Some(change_set),
    )
    .await?;
    let live = lane.live().await?.section_packs.context("packs")?;
    assert_eq!((generations(Some(&live)), live.patches.len()), (vec![1], 1));
    assert_eq!(
        joined(lane.answer(PNU_A).await?)?,
        object(&changed, NEXT_SNAPSHOT)?
    );

    // The preview serves generation 1's base, which is the state the rollback returns to.
    // A pack lane is read by its pack keys.
    let pnus = vec![key_of(PNU_A), key_of(PNU_B)];
    let base = live_answering(&rows, 200, 0, |body| body).await?;
    let held = monitor::check_at(
        &lane.store,
        &base.uri(),
        &pnus,
        3_000.0,
        &monitor::Target::Generation(1),
    )
    .await?;
    assert!(held.passed, "{held:?}");

    let config = |dry_run| RollbackConfig {
        output: lane.output(),
        target: PREVIOUS_PACK_STATE.to_owned(),
        reason: REASON.to_owned(),
        dry_run,
        gateway_base_url: lane.gateway.uri(),
    };
    let (_, manifest) = check_rollback(&config(true), &lane.store).await?;
    let back = manifest.section_packs.context("the dry run names packs")?;
    assert_eq!((generations(Some(&back)), back.patches.len()), (vec![1], 0));
    assert_eq!(
        lane.live()
            .await?
            .section_packs
            .context("packs")?
            .patches
            .len(),
        1
    );

    roll_back(&config(false), &lane.store).await?;
    let served = lane.live().await?.section_packs.context("packs")?;
    assert_eq!(
        (generations(Some(&served)), served.patches.len()),
        (vec![1], 0)
    );
    assert_eq!(
        joined(lane.answer(PNU_A).await?)?,
        object(&rows[0], SNAPSHOT)?
    );
    Ok(())
}

/// The parcel lane's shape (2026-10-18): generation 1 carried a pack patch when generation 2
/// replaced it, so the previous pack state is generation 1 with that patch. The preview serves that
/// recorded state exactly (`?packs=h<name>`) and the rehearsal holds it to the state's own packs.
#[tokio::test]
async fn the_preview_read_is_held_to_the_recorded_state_with_its_pack_patch() -> anyhow::Result<()>
{
    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let lane = Lane::serving_objects("rollback-recorded", &rows).await?;
    lane.cut_over(&rows).await?;
    let changed = changed_row()?;
    let patch = lane
        .bake(
            std::slice::from_ref(&changed),
            NEXT_SNAPSHOT,
            Some((1, &[PNU_A], &[])),
        )
        .await?;
    let change_set = write_change_set(
        &lane.work,
        (SNAPSHOT, NEXT_SNAPSHOT),
        (0, 1, 0),
        &[PNU_A],
        &[],
    )?;
    lane.publish_with(
        Some(lane.summaries("patch", &[&patch])?),
        NEXT_SNAPSHOT,
        2,
        None,
        Some(change_set),
    )
    .await?;
    let current = vec![changed.clone(), empty_row(PNU_B)];
    let documents = vec![sections::DOCUMENTS.to_owned()];
    let rebaked = lane
        .bake_sections(&current, NEXT_SNAPSHOT, None, &documents, 2)
        .await?;
    lane.publish(
        lane.summaries("rebake", &[&rebaked])?,
        NEXT_SNAPSHOT,
        None,
        None,
    )
    .await?;

    let config = |dry_run| RollbackConfig {
        output: lane.output(),
        target: PREVIOUS_PACK_STATE.to_owned(),
        reason: REASON.to_owned(),
        dry_run,
        gateway_base_url: lane.gateway.uri(),
    };
    let (key, manifest) = check_rollback(&config(true), &lane.store).await?;
    let back = manifest.section_packs.context("packs")?;
    assert_eq!((generations(Some(&back)), back.patches.len()), (vec![1], 1));
    let name = key
        .rsplit('/')
        .next()
        .and_then(|file| file.strip_suffix(".json"))
        .context("a history file name")?
        .to_owned();

    // A preview answering the recorded state, and only when asked for it by name.
    let base_b = object(&rows[1], SNAPSHOT)?;
    // A pack lane is read by its pack keys.
    let pnus = vec![key_of(PNU_A), key_of(PNU_B)];
    let target = monitor::Target::recorded(&lane.store, &name).await?;
    let faithful = recorded_preview(
        &name,
        &[
            (PNU_A, object(&changed, NEXT_SNAPSHOT)?),
            (PNU_B, base_b.clone()),
        ],
    )
    .await?;
    let held = monitor::check_at(&lane.store, &faithful.uri(), &pnus, 3_000.0, &target).await?;
    assert!(held.passed, "{held:?}");
    // Generation 1's base alone is not the recorded state: the patched PNU drifts.
    let base_only = recorded_preview(
        &name,
        &[(PNU_A, object(&rows[0], SNAPSHOT)?), (PNU_B, base_b)],
    )
    .await?;
    let drifted = monitor::check_at(&lane.store, &base_only.uri(), &pnus, 3_000.0, &target).await?;
    assert_eq!(drifted.drifted_from_served, vec![key_of(PNU_A)]);

    roll_back(&config(false), &lane.store).await?;
    let served = lane.live().await?.section_packs.context("packs")?;
    assert_eq!(
        (generations(Some(&served)), served.patches.len()),
        (vec![1], 1)
    );
    assert_eq!(
        joined(lane.answer(PNU_A).await?)?,
        object(&changed, NEXT_SNAPSHOT)?
    );
    Ok(())
}

/// The parcel lane's whole bake is two passes, its documents and the `places` index, of one generation.
/// Generation 2 of a newer snapshot goes over generation 1, and the rollback serves both sections of 1.
#[tokio::test]
async fn the_parcel_lane_rolls_back_to_the_generation_its_publish_replaced() -> anyhow::Result<()> {
    use crate::by_pnu_serving_manifest::{ServedManifest, ServingManifest};
    use crate::by_pnu_serving_store::ByPnuServingStore;
    use crate::r2_layout::by_pnu;

    let lane = ByPnuLane::Parcel;
    let id = uuid::Uuid::now_v7();
    let dirs = Work {
        root: std::env::temp_dir().join(format!("foundation-platform-parcel-packs-{id}")),
        work: std::env::temp_dir().join(format!("foundation-platform-parcel-packs-work-{id}")),
    };
    std::fs::create_dir_all(&dirs.root)?;
    std::fs::create_dir_all(&dirs.work)?;
    let output = ProfileStoreConfig::Local {
        root: dirs.root.clone(),
    };
    let store = ByPnuServingStore::open(lane, &output)?;
    let row = |pnu: &str, area: u64| {
        let mut row = super::sections::tests::parcel_row();
        row.insert("pnu".to_owned(), json!(pnu));
        row.insert("area_m2".to_owned(), json!(area));
        super::placed(row)
    };
    let table = sections::gold_table(lane).table_name.to_string();

    // The manifest the packs took over from: objects alone.
    let objects = ServingManifest {
        schema_version: 2,
        unit: lane.unit().to_owned(),
        base_generation: 1,
        base_object_count: 2,
        document_schema_version: document_schema_version(lane).to_owned(),
        gold_table: table.clone(),
        gold_iceberg_snapshot_id: SNAPSHOT.to_owned(),
        reflected_gold_iceberg_snapshot_id: SNAPSHOT.to_owned(),
        pnu_prefix_length: crate::by_pnu_gateway_contract::by_pnu_serving_patch_policy()?
            .pnu_prefix_length,
        patches: Vec::new(),
        object_count: 2,
        published_at_utc: "2026-01-01T00:00:00Z".to_owned(),
        verified_rebase: None,
        reflected_gold_snapshot_tag: None,
        section_packs: None,
        hold: None,
    }
    .to_bytes()?;
    store
        .write_manifest(by_pnu::manifest_key(lane)?, &objects, &"a".repeat(64), None)
        .await?;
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
    super::write_installed_release(&release, lane, false)?;

    for (generation, snapshot, area) in [(1, SNAPSHOT, 512), (2, NEXT_SNAPSHOT, 640)] {
        let rows = vec![row(PNU_A, area), row(PNU_B, 300)];
        let mut passes = Vec::new();
        for section in &lane.section_packs()?.sections {
            let config = BakeConfig {
                lane,
                output: output.clone(),
                generation: Some(generation),
                sections: vec![section.clone()],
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
                table: table.clone(),
                ..pack_provenance(snapshot)
            };
            passes.push(
                bake::bake(
                    &config,
                    &store,
                    &provenance,
                    &rows,
                    &std::collections::BTreeMap::new(),
                    &Renderer::Parcel,
                    None,
                )
                .await?,
            );
        }
        let index = passes.pop().context("the index pass")?;
        let mut summary = passes.pop().context("the document pass")?;
        summary.add_index(index);
        let summaries = dirs.work.join(format!("g{generation}"));
        std::fs::create_dir_all(&summaries)?;
        std::fs::write(summaries.join("0.json"), serde_json::to_vec(&summary)?)?;
        // Only the first publish is the cut-over, so only it shows the gates' evidence.
        let evidence = if generation == 1 {
            let equality = dirs.work.join("equality.json");
            equality::write_evidence(
                &equality,
                &equality::verify(&EqualityConfig {
                    lane,
                    summary_dir: summaries.clone(),
                    generation,
                    expected_documents: 2,
                    evidence_path: equality.clone(),
                })?,
            )?;
            let latency = latency(lane, &equality, None, &dirs.work.join("latency.json"))?;
            Some((equality, latency))
        } else {
            None
        };
        publish::publish(
            &PublishConfig {
                lane,
                output: output.clone(),
                summary_dir: Some(summaries),
                expected_gold_snapshot: snapshot.to_owned(),
                gold_record_count: Some(2),
                installed_release: release.clone(),
                equality_evidence: evidence.as_ref().map(|(equality, _)| equality.clone()),
                latency_evidence: evidence.map(|(_, latency)| latency),
                change_set: None,
            },
            &store,
            &gateway.uri(),
        )
        .await?;
    }
    let area = || async {
        let answer = inspect::inspect(&store, &key_of(PNU_A), None).await?;
        anyhow::Ok(answer["document"]["area_m2"].clone())
    };
    let served = || async {
        let live = ServedManifest::parse(lane, &store.read_manifest().await?.0)?;
        anyhow::Ok(generations(live.section_packs.as_ref()))
    };
    assert_eq!((served().await?, area().await?), (vec![2, 2], json!(640)));

    let config = |dry_run| RollbackConfig {
        output: output.clone(),
        target: PREVIOUS_PACK_STATE.to_owned(),
        reason: REASON.to_owned(),
        dry_run,
        gateway_base_url: gateway.uri(),
    };
    let (_, named) = check_rollback(&config(true), &store).await?;
    assert_eq!(generations(named.section_packs.as_ref()), vec![1, 1]);
    assert_eq!(served().await?, vec![2, 2], "a dry run moved the manifest");
    roll_back(&config(false), &store).await?;
    assert_eq!((served().await?, area().await?), (vec![1, 1], json!(512)));
    Ok(())
}

/// The building lane is pack-only: the manifest it served before its cut-over,
/// objects only, is still in the history, and a rollback to it is refused, dry run or not.
#[tokio::test]
async fn a_pack_only_lane_never_rolls_back_to_its_objects() -> anyhow::Result<()> {
    use crate::r2_layout::by_pnu;

    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let lane = Lane::serving_objects("rollback-to-objects", &rows).await?;
    lane.cut_over(&rows).await?;
    assert!(super::LANE.policy()?.pack_only);
    let mut objects_only = None;
    for key in lane
        .store
        .list_all(&by_pnu::manifest_history_prefix(super::LANE)?)
        .await?
    {
        let recorded = crate::by_pnu_serving_manifest::ServedManifest::parse(
            super::LANE,
            &lane.store.read_bytes(&key).await?,
        )?;
        if recorded.section_packs.is_none() {
            objects_only = Some(key);
        }
    }
    let key = objects_only.context("the history keeps the manifest from before the cut-over")?;
    for dry_run in [true, false] {
        let config = RollbackConfig {
            output: lane.output(),
            target: key.clone(),
            reason: REASON.to_owned(),
            dry_run,
            gateway_base_url: lane.gateway.uri(),
        };
        let refused = if dry_run {
            check_rollback(&config, &lane.store).await.err()
        } else {
            roll_back(&config, &lane.store).await.err()
        }
        .context("a rollback to the objects was accepted")?;
        assert!(format!("{refused:#}").contains("pack_only"), "{refused:#}");
    }
    assert_eq!(
        generations(lane.live().await?.section_packs.as_ref()),
        vec![1]
    );
    Ok(())
}

/// A preview that answers `answers` only to a request for the recorded state `name`.
async fn recorded_preview(
    name: &str,
    answers: &[(&str, Vec<u8>)],
) -> anyhow::Result<wiremock::MockServer> {
    use wiremock::matchers::query_param;

    let prefix = &super::LANE.policy()?.request_path.prefix;
    let server = MockServer::start().await;
    for (pnu, body) in answers {
        Mock::given(method("GET"))
            .and(path(format!("{prefix}{pnu}")))
            .and(query_param("packs", format!("h{name}")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
            .mount(&server)
            .await;
    }
    Ok(server)
}
