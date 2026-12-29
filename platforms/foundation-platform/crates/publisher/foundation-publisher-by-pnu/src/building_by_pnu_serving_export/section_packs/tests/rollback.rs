//! The rollback lever of a pack lane is its previous pack state: the previous
//! generation, or the live generation without its newest pack patch.

use std::collections::BTreeSet;
use std::path::PathBuf;

use anyhow::Context as _;
use serde_json::{json, Map as JsonMap, Value as JsonValue};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::{
    changed_row, empty_row, joined, key_of, object, pack_provenance, spark_row, write_change_set,
    Lane, LATER_SNAPSHOT, NEXT_SNAPSHOT, PNU_A, PNU_B, SNAPSHOT, UNIT,
};
use crate::building_by_pnu_serving_export::section_packs::bake::{self, BakeConfig};
use crate::building_by_pnu_serving_export::section_packs::pack_lane_tests::Work;
use crate::building_by_pnu_serving_export::section_packs::publish::{
    self, ChangeSetPaths, Numbers, NumbersChange, PublishConfig,
};
use crate::building_by_pnu_serving_export::section_packs::sections::{PackProvenance, Renderer};
use crate::building_by_pnu_serving_export::section_packs::{inspect, sections};
use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::by_pnu_serving_manifest::{ServedManifest, ServingManifest};
use crate::by_pnu_serving_manifest_publish::previous_generation::PREVIOUS_PACK_STATE;
use crate::by_pnu_serving_manifest_publish::{
    check_rollback, document_schema_version, roll_back, RollbackConfig, RELEASE,
};
use crate::by_pnu_serving_patch_export::PatchTarget;
use crate::by_pnu_serving_state::read_state;
use crate::by_pnu_serving_store::ByPnuServingStore;
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::r2_layout::by_pnu;

/// A number a parcel of the dong has left behind: no document of its own.
const OLD_NUMBER: &str = "9999900000100990000";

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
/// dry run names without writing and the retention window bounds.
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
    lane.publish(lane.summaries("rebake", &[&rebaked])?, SNAPSHOT, None)
        .await?;
    assert_eq!(
        generations(lane.live().await?.section_packs.as_ref()),
        vec![2]
    );
    assert_eq!(
        joined(lane.answer(PNU_A).await?)?,
        object(&changed[0], SNAPSHOT)?
    );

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
            "pack_format_versions": [format],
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
    lane.publish(lane.summaries("rebake", &[&rebaked])?, SNAPSHOT, None)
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
        .publish(summaries.clone(), NEXT_SNAPSHOT, None)
        .await
        .err()
        .context("a held lane was published")?;
    assert!(format!("{refused:#}").contains(REASON), "{refused:#}");
    assert_eq!(lane.store.read_manifest().await?.0, before);

    roll_back(&config(RELEASE), &lane.store).await?;
    let released = lane.live().await?;
    assert_eq!(released.hold, None);
    assert_eq!(generations(released.section_packs.as_ref()), vec![1]);
    lane.publish(summaries, NEXT_SNAPSHOT, None).await?;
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
    lane.publish(lane.summaries("rebake", &[&rebaked])?, SNAPSHOT, None)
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
            change_set: None,
            numbers: None,
            editions: std::collections::BTreeMap::new(),
            closed_revision: None,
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
    lane.publish(lane.summaries("rebake", &[&rebaked])?, SNAPSHOT, None)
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
        &[&key_of(PNU_A)],
        &[],
    )?;
    lane.publish_with(
        Some(lane.summaries("patch", &[&patch])?),
        NEXT_SNAPSHOT,
        2,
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
            .exists(&by_pnu::manifest_before_change_key(
                super::LANE,
                by_pnu::manifest_key(super::LANE)?,
            )?)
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
    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let lane = Lane::serving_objects("rollback-format", &rows).await?;
    lane.cut_over(&rows).await?;
    let documents = vec![sections::DOCUMENTS.to_owned()];
    let rebaked = lane
        .bake_sections(&rows, SNAPSHOT, None, &documents, 2)
        .await?;
    lane.publish(lane.summaries("rebake", &[&rebaked])?, SNAPSHOT, None)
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
/// pack state is that generation without its newest patch.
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
        &[&key_of(PNU_A)],
        &[],
    )?;
    lane.publish_with(
        Some(lane.summaries("patch", &[&patch])?),
        NEXT_SNAPSHOT,
        2,
        Some(change_set),
    )
    .await?;
    let live = lane.live().await?.section_packs.context("packs")?;
    assert_eq!((generations(Some(&live)), live.patches.len()), (vec![1], 1));
    assert_eq!(
        joined(lane.answer(PNU_A).await?)?,
        object(&changed, NEXT_SNAPSHOT)?
    );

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
/// replaced it, so the previous pack state is generation 1 with that patch.
#[tokio::test]
async fn a_generation_replaced_with_a_patch_on_it_rolls_back_to_both() -> anyhow::Result<()> {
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
        &[&key_of(PNU_A)],
        &[],
    )?;
    lane.publish_with(
        Some(lane.summaries("patch", &[&patch])?),
        NEXT_SNAPSHOT,
        2,
        Some(change_set),
    )
    .await?;
    let current = vec![changed.clone(), empty_row(PNU_B)];
    let documents = vec![sections::DOCUMENTS.to_owned()];
    let rebaked = lane
        .bake_sections(&current, NEXT_SNAPSHOT, None, &documents, 2)
        .await?;
    lane.publish(lane.summaries("rebake", &[&rebaked])?, NEXT_SNAPSHOT, None)
        .await?;

    let config = |dry_run| RollbackConfig {
        output: lane.output(),
        target: PREVIOUS_PACK_STATE.to_owned(),
        reason: REASON.to_owned(),
        dry_run,
        gateway_base_url: lane.gateway.uri(),
    };
    let (_, manifest) = check_rollback(&config(true), &lane.store).await?;
    let back = manifest.section_packs.context("packs")?;
    assert_eq!((generations(Some(&back)), back.patches.len()), (vec![1], 1));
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

/// The parcel lane over a local store, serving objects alone until its first generation.
struct Parcel {
    dirs: Work,
    output: ProfileStoreConfig,
    store: ByPnuServingStore,
    gateway: MockServer,
}

type Row = JsonMap<String, JsonValue>;

impl Parcel {
    const LANE: ByPnuLane = ByPnuLane::Parcel;

    async fn open() -> anyhow::Result<Self> {
        let lane = Self::LANE;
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
        // The manifest the packs took over from: objects alone.
        let objects = ServingManifest {
            schema_version: 2,
            unit: lane.unit().to_owned(),
            base_generation: 1,
            base_object_count: 2,
            document_schema_version: document_schema_version(lane).to_owned(),
            gold_table: sections::gold_table(lane).table_name.to_string(),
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
        super::write_installed_release(&dirs.work.join("release"), lane, false)?;
        Ok(Self {
            dirs,
            output,
            store,
            gateway,
        })
    }

    fn row(pnu: &str, area: u64) -> Row {
        let mut row = super::sections::tests::parcel_row();
        row.insert("pnu".to_owned(), json!(pnu));
        row.insert("area_m2".to_owned(), json!(area));
        super::placed(row)
    }

    /// Bakes the documents and the numbers as the two passes a run makes of them, each with the
    /// keys a patch deletes. A patch's rows are its upserts.
    async fn bake(
        &self,
        snapshot: &str,
        (generation, patch): (Option<u64>, Option<u64>),
        (documents, numbers): (&[Row], &[Row]),
    ) -> anyhow::Result<PathBuf> {
        let lane = Self::LANE;
        let mut passes = Vec::new();
        let own_pnu = |pnu: &str| pnu.to_owned();
        let keyed: [(&[Row], &dyn Fn(&str) -> String); 2] =
            [(documents, &key_of), (numbers, &own_pnu)];
        for (section, (rows, key)) in lane.section_packs()?.sections.iter().zip(keyed) {
            let config = BakeConfig {
                lane,
                output: self.output.clone(),
                generation,
                sections: vec![section.clone()],
                patch: patch.map(|patch| PatchTarget {
                    patch,
                    deleted: BTreeSet::new(),
                }),
                upserts: patch.map(|_| {
                    rows.iter()
                        .filter_map(|row| row["pnu"].as_str().map(key))
                        .collect()
                }),
                pnu_prefix: None,
                expected_gold_snapshot: None,
                max_concurrency: 4,
                summary_path: self.dirs.work.join("unused.json"),
                sample_candidates_per_million: None,
                progress: None,
            };
            let provenance = PackProvenance {
                table: sections::gold_table(lane).table_name.to_string(),
                ..pack_provenance(snapshot)
            };
            passes.push(
                bake::bake(&config, &self.store, &provenance, rows, &Renderer::Parcel).await?,
            );
        }
        let index = passes.pop().context("the index pass")?;
        let mut summary = passes.pop().context("the document pass")?;
        summary.add_index(index);
        let summaries = self.dirs.work.join(format!("g{generation:?}-p{patch:?}"));
        std::fs::create_dir_all(&summaries)?;
        std::fs::write(summaries.join("0.json"), serde_json::to_vec(&summary)?)?;
        Ok(summaries)
    }

    async fn publish(
        &self,
        summaries: PathBuf,
        snapshot: &str,
        documents: u64,
        change_set: Option<ChangeSetPaths>,
        numbers: Numbers,
    ) -> anyhow::Result<crate::by_pnu_section_pack_manifest::SectionPacksState> {
        publish::publish(
            &PublishConfig {
                lane: Self::LANE,
                output: self.output.clone(),
                summary_dir: Some(summaries),
                expected_gold_snapshot: snapshot.to_owned(),
                gold_record_count: Some(documents),
                installed_release: self.dirs.work.join("release"),
                change_set,
                numbers: Some(numbers),
                editions: std::collections::BTreeMap::new(),
                closed_revision: None,
            },
            &self.store,
            &self.gateway.uri(),
        )
        .await
    }

    /// A whole generation of `documents` and `numbers`.
    async fn generation(
        &self,
        generation: u64,
        snapshot: &str,
        documents: &[Row],
        numbers: &[Row],
    ) -> anyhow::Result<()> {
        let summaries = self
            .bake(snapshot, (Some(generation), None), (documents, numbers))
            .await?;
        let count = u64::try_from(documents.len())?;
        self.publish(
            summaries,
            snapshot,
            count,
            None,
            Numbers {
                snapshot: snapshot.to_owned(),
                record_count: u64::try_from(numbers.len())?,
                change: None,
            },
        )
        .await?;
        Ok(())
    }

    /// The change set of `upserts`, `new` of them new, between two snapshots, in a folder of its own.
    fn change_set(
        &self,
        name: &str,
        (from, to): (&str, &str),
        new: u64,
        upserts: &[&str],
    ) -> anyhow::Result<ChangeSetPaths> {
        let folder = self.dirs.work.join(name);
        std::fs::create_dir_all(&folder)?;
        write_change_set(
            &folder,
            (from, to),
            (new, u64::try_from(upserts.len())?, 0),
            upserts,
            &[],
        )
    }
}

/// The parcel lane's whole bake is two passes, its documents and the `places` index, of one generation.
/// Generation 2 of a newer snapshot goes over generation 1, and the rollback serves both sections of 1.
/// The index holds more numbers than there are documents: a number a parcel has left behind.
#[tokio::test]
async fn the_parcel_lane_rolls_back_to_the_generation_its_publish_replaced() -> anyhow::Result<()> {
    let lane = Parcel::LANE;
    let parcel = Parcel::open().await?;
    for (generation, snapshot, area) in [(1, SNAPSHOT, 512), (2, NEXT_SNAPSHOT, 640)] {
        let documents = [Parcel::row(PNU_A, area), Parcel::row(PNU_B, 300)];
        let mut numbers = documents.to_vec();
        numbers.push(Parcel::row(OLD_NUMBER, 0));
        parcel
            .generation(generation, snapshot, &documents, &numbers)
            .await?;
    }
    let store = &parcel.store;
    let area = || async {
        let answer = inspect::inspect(store, &key_of(PNU_A), None).await?;
        anyhow::Ok(answer["document"]["area_m2"].clone())
    };
    let served = || async {
        let live = ServedManifest::parse(lane, &store.read_manifest().await?.0)?;
        anyhow::Ok(generations(live.section_packs.as_ref()))
    };
    assert_eq!((served().await?, area().await?), (vec![2, 2], json!(640)));

    let config = |dry_run| RollbackConfig {
        output: parcel.output.clone(),
        target: PREVIOUS_PACK_STATE.to_owned(),
        reason: REASON.to_owned(),
        dry_run,
        gateway_base_url: parcel.gateway.uri(),
    };
    let (_, named) = check_rollback(&config(true), store).await?;
    assert_eq!(generations(named.section_packs.as_ref()), vec![1, 1]);
    assert_eq!(served().await?, vec![2, 2], "a dry run moved the manifest");
    roll_back(&config(false), store).await?;
    assert_eq!((served().await?, area().await?), (vec![1, 1], json!(512)));
    Ok(())
}

/// A patch carries what changed of each: a number alone writes no document pack, a document alone
/// no index pack, and the manifest says so of both, so a reader looks for neither.
#[tokio::test]
async fn a_patch_holds_the_documents_and_the_numbers_that_changed_each_on_its_own(
) -> anyhow::Result<()> {
    let parcel = Parcel::open().await?;
    let documents = [Parcel::row(PNU_A, 512), Parcel::row(PNU_B, 300)];
    parcel
        .generation(1, SNAPSHOT, &documents, &documents)
        .await?;

    let number = [Parcel::row(OLD_NUMBER, 0)];
    let summaries = parcel
        .bake(NEXT_SNAPSHOT, (None, Some(1)), (&[], &number))
        .await?;
    let step = (SNAPSHOT, NEXT_SNAPSHOT);
    let numbers = |record_count, paths| Numbers {
        snapshot: NEXT_SNAPSHOT.to_owned(),
        record_count,
        change: Some(NumbersChange {
            reflected_snapshot: SNAPSHOT.to_owned(),
            paths,
        }),
    };
    // Held to its own change set: one that names no number refuses the pack that holds one.
    let empty = || parcel.change_set("documents-1", step, 0, &[]);
    assert!(parcel
        .publish(
            summaries.clone(),
            NEXT_SNAPSHOT,
            2,
            Some(empty()?),
            numbers(3, parcel.change_set("numbers-0", step, 0, &[])?),
        )
        .await
        .is_err());
    let state = parcel
        .publish(
            summaries,
            NEXT_SNAPSHOT,
            2,
            Some(empty()?),
            numbers(3, parcel.change_set("numbers-1", step, 1, &[OLD_NUMBER])?),
        )
        .await?;
    let index = &Parcel::LANE.section_packs()?.index_sections[0];
    assert!(state.patches[0].units.is_empty());
    assert_eq!(state.patches[0].units_of(index), [UNIT]);
    assert_eq!(state.document_count, 2);

    let changed = [Parcel::row(PNU_A, 640)];
    let summaries = parcel
        .bake(LATER_SNAPSHOT, (None, Some(2)), (&changed, &[]))
        .await?;
    let step = (NEXT_SNAPSHOT, LATER_SNAPSHOT);
    let state = parcel
        .publish(
            summaries,
            LATER_SNAPSHOT,
            2,
            Some(parcel.change_set("documents-2", step, 0, &[&key_of(PNU_A)])?),
            Numbers {
                snapshot: LATER_SNAPSHOT.to_owned(),
                record_count: 3,
                change: Some(NumbersChange {
                    reflected_snapshot: NEXT_SNAPSHOT.to_owned(),
                    paths: parcel.change_set("numbers-2", step, 0, &[])?,
                }),
            },
        )
        .await?;
    assert_eq!(state.patches[0].units, [UNIT]);
    assert!(state.patches[0].units_of(index).is_empty());
    let answer = inspect::inspect(&parcel.store, &key_of(PNU_A), None).await?;
    assert_eq!(answer["document"]["area_m2"], json!(640));
    Ok(())
}

/// The building lane is pack-only: the manifest it served before its cut-over,
/// objects only, is still in the history, and a rollback to it is refused, dry run or not.
#[tokio::test]
async fn a_pack_only_lane_never_rolls_back_to_its_objects() -> anyhow::Result<()> {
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
