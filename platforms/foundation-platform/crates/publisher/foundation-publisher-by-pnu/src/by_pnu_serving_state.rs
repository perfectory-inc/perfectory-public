//! Reports what a by-PNU serving lane has to do (for scheduled jobs).
//!
//! The scheduled bake (`scripts/ops/by-pnu-serving-bake.sh`) asks one question before it scans
//! anything: has the published state already reflected the Gold table's settled head? The
//! manifest in the bucket is the record, so the answer is read from there and
//! from the Iceberg catalog, never from a file the job keeps beside them.
//!
//! It also reports what the bake needs to choose between a patch and a full bake: the patches
//! the base carries, the changes they hold, the document schema the base was baked with against
//! the one the export bakes now, and the contract's bounds — the bake reads the bounds from
//! here, so the contract is read in one place. And it names every generation and every patch of
//! the base that holds any object, published or not: new ones are numbered above all of them.
//!
//! When the manifest carries a `section_packs` block, the lane serves from packs
//! and the bake bakes pack patches instead of objects: the state then also reports the packs'
//! reflected snapshot, each section's generation and floor, the patches some section still reads,
//! and every generation and patch number that holds any pack.
//!
//! Read-only: it writes one small JSON file at `FOUNDATION_PLATFORM_BY_PNU_SERVING_STATE_PATH`.
//! A manifest that cannot be read is an error, not "nothing published": the first publication
//! of a lane stays an explicit operator step.

use std::collections::BTreeSet;
use std::path::PathBuf;

use anyhow::{bail, Context};
use serde::Serialize;

use crate::by_pnu_gateway_contract::{by_pnu_serving_patch_policy, ByPnuLane};
use crate::by_pnu_section_pack_manifest::SectionPacksState;
use crate::by_pnu_serving_manifest::ServedManifest;
use crate::by_pnu_serving_manifest_publish::{
    document_schema_revision, document_schema_version, gold_table,
    readable_document_schema_versions,
};
use crate::by_pnu_serving_store::{local_root, ByPnuServingStore};
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::r2_layout::by_pnu;
use foundation_shared_kernel::settings;

const STATE_SCHEMA_VERSION: &str = "foundation-platform.by_pnu_serving_state.v2";
const STATE_PATH_ENV: &str = foundation_shared_kernel::settings::names::BY_PNU_SERVING_STATE_PATH;

/// What the bake needs to decide whether to run, and how.
#[derive(Debug, Serialize, PartialEq)]
pub struct LaneState {
    schema_version: &'static str,
    unit: &'static str,
    gold_table: &'static str,
    /// `None` when the Gold table has no snapshot yet; the bake then has nothing to do.
    gold_iceberg_snapshot_id: Option<String>,
    /// The document schema the export bakes now.
    document_schema_version: &'static str,
    /// The schema registry revision the export bakes now; `None` for a lane the
    /// registry does not list.
    document_schema_revision: Option<u32>,
    /// The document schemas a served state may hold for this release to patch over it: the one
    /// it bakes, then the earlier versions that one only adds optional fields to.
    readable_document_schema_versions: Vec<&'static str>,
    published: PublishedState,
    /// Every generation with at least one object, ascending; includes the published base.
    generations_with_objects: Vec<u64>,
    /// Every patch of the published base with at least one object, ascending.
    patches_with_objects: Vec<u64>,
    /// The packs the lane serves from; `None` while it serves objects.
    section_packs: Option<PackLaneState>,
    /// Why the lane publishes nothing, when a rollback holds it.
    held: Option<String>,
    policy: PatchBounds,
}

/// The pack lane, as the manifest's `section_packs` block and the bucket's listing state it.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct PackLaneState {
    /// The Gold table the packs were baked from; a takeover's switch moves it.
    gold_table: String,
    /// The packs are of another pack format than the contract's.
    ///
    /// The run bakes a whole generation as a takeover's switch does
    /// (`SectionPacksState::is_other_format`).
    format_switch: bool,
    reflected_gold_iceberg_snapshot_id: String,
    /// The document schema the base generation was baked under.
    document_schema_version: String,
    /// The schema of the newest documents served: the newest patch's, else the base's.
    newest_document_schema_version: String,
    /// Every schema an answer may be stamped with: the base's and every listed patch's.
    served_document_schema_versions: Vec<String>,
    /// The registry revision of the base and of every listed patch, in that order, `null` where
    /// it was not recorded: the bake reads a move to the export's revision as a record that
    /// explains a change set over the delta bound.
    served_document_schema_revisions: Vec<Option<u32>>,
    document_count: u64,
    newest_patch: u64,
    /// The most patches any one section reads (its live patches).
    max_live_patches: usize,
    /// The changes held by the patches some section still reads.
    cumulative_changes: u64,
    sections: Vec<PackSectionState>,
    /// Every generation of any section holding at least one pack, ascending.
    generations_with_packs: Vec<u64>,
    /// Every patch number used under any section and generation, published or not, ascending.
    patches_with_packs: Vec<u64>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct PackSectionState {
    name: String,
    generation: u64,
    patch_floor: u64,
}

/// The served state, as the manifest states it.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct PublishedState {
    manifest_schema_version: u32,
    base_generation: u64,
    base_object_count: u64,
    /// The base's document schema.
    document_schema_version: String,
    /// The Gold table the served state was baked from. When a lane's table is taken over by
    /// another it differs from the lane's `gold_table`, and only a full bake
    /// of the new one can follow: no change set spans two tables.
    gold_table: String,
    gold_iceberg_snapshot_id: String,
    reflected_gold_iceberg_snapshot_id: String,
    patch_count: usize,
    newest_patch: u64,
    cumulative_changes: u64,
    object_count: u64,
    /// The prefix length the patches are listed by. When it differs from the contract's and there
    /// are patches, only a full bake can write the next manifest.
    pnu_prefix_length: usize,
}

#[derive(Debug, Serialize, PartialEq)]
struct PatchBounds {
    max_patches: usize,
    max_cumulative_change_ratio: f64,
    max_delta_fraction: f64,
    pnu_prefix_length: usize,
}

/// `show-parcel-by-pnu-serving-state`.
///
/// # Errors
/// Refuses when the manifest or the catalog cannot be read, or the state file cannot be written.
pub async fn run_parcel() -> anyhow::Result<()> {
    run(ByPnuLane::Parcel).await
}

/// `show-building-by-pnu-serving-state`.
///
/// # Errors
/// Refuses when the manifest or the catalog cannot be read, or the state file cannot be written.
pub async fn run_building() -> anyhow::Result<()> {
    run(ByPnuLane::Building).await
}

/// `show-<lane>-by-pnu-serving-state` of any lane. A pack-only lane that has no manifest yet
/// (its first publish is the pack-only cut-over) writes only that it is not cut
/// over, so the scheduled bake leaves it to the operator.
///
/// # Errors
/// Refuses when the manifest or the catalog cannot be read, or the state file cannot be written.
pub async fn run(lane: ByPnuLane) -> anyhow::Result<()> {
    let output = ProfileStoreConfig::parse(
        &settings::one(&lane.env("OUTPUT_STORAGE_DRIVER"))?.unwrap_or_else(|| "local".to_owned()),
        local_root(settings::one(&lane.env("OUTPUT_ROOT"))?),
    )?;
    let store = ByPnuServingStore::open(lane, &output)?;
    if lane.pack_lane().is_some() && !store.exists(by_pnu::manifest_key(lane)?).await? {
        return write_json(&NotCutOver {
            schema_version: STATE_SCHEMA_VERSION,
            unit: lane.unit(),
            cut_over: false,
            gold_iceberg_snapshot_id: current_snapshot(gold_table(lane)).await?,
        });
    }
    let state = read_state(&store, current_snapshot(gold_table(lane)).await?).await?;
    write_state(&state)
}

/// The state of a pack-only lane before its first publish, with its Gold table's head: the snapshot its store serves
/// nothing of yet (the AWS bake reports it, W134).
#[derive(Serialize)]
struct NotCutOver {
    schema_version: &'static str,
    unit: &'static str,
    cut_over: bool,
    gold_iceberg_snapshot_id: Option<String>,
}

fn write_json(value: &impl Serialize) -> anyhow::Result<()> {
    let path = PathBuf::from(
        settings::one(STATE_PATH_ENV)?.with_context(|| format!("{STATE_PATH_ENV} is required"))?,
    );
    if !path.is_absolute() {
        bail!("{STATE_PATH_ENV} must be an absolute path");
    }
    let body = serde_json::to_vec_pretty(value).context("serialize the lane state")?;
    std::fs::write(&path, body).with_context(|| format!("failed to write {}", path.display()))
}

/// The lane's state from its store and the Gold table's current snapshot.
///
/// # Errors
/// Refuses when the manifest cannot be read or a listing fails.
pub async fn read_state(
    store: &ByPnuServingStore,
    gold_iceberg_snapshot_id: Option<String>,
) -> anyhow::Result<LaneState> {
    let lane = store.lane();
    let raw = store
        .read_bytes(by_pnu::manifest_key(lane)?)
        .await
        .with_context(|| format!("the {} serving manifest could not be read", lane.unit()))?;
    let manifest = ServedManifest::parse(lane, &raw)
        .with_context(|| format!("the {} serving manifest does not parse", lane.unit()))?;
    let policy = by_pnu_serving_patch_policy()?;
    Ok(LaneState {
        schema_version: STATE_SCHEMA_VERSION,
        unit: lane.unit(),
        gold_table: gold_table(lane).as_str(),
        gold_iceberg_snapshot_id,
        document_schema_version: document_schema_version(lane),
        document_schema_revision: document_schema_revision(lane),
        readable_document_schema_versions: readable_document_schema_versions(lane),
        published: PublishedState {
            manifest_schema_version: policy.manifest_schema_version,
            base_generation: manifest.base_generation,
            base_object_count: manifest.base_object_count,
            document_schema_version: manifest.document_schema_version.clone(),
            gold_table: manifest.gold_table.clone(),
            gold_iceberg_snapshot_id: manifest.gold_iceberg_snapshot_id.clone(),
            reflected_gold_iceberg_snapshot_id: manifest.reflected_gold_iceberg_snapshot_id.clone(),
            patch_count: manifest.patches.len(),
            newest_patch: manifest.newest_patch(),
            cumulative_changes: manifest.cumulative_changes(),
            object_count: manifest.object_count,
            pnu_prefix_length: manifest.pnu_prefix_length,
        },
        generations_with_objects: ascending(store.list_generations_with_objects().await?),
        patches_with_objects: ascending(
            store
                .list_patches_with_objects(manifest.base_generation)
                .await?,
        ),
        section_packs: match &manifest.section_packs {
            Some(packs) => Some(pack_lane_state(store, packs).await?),
            None => None,
        },
        held: manifest.hold.as_ref().map(ToString::to_string),
        policy: PatchBounds {
            max_patches: policy.max_patches,
            max_cumulative_change_ratio: policy.max_cumulative_change_ratio,
            max_delta_fraction: policy.max_delta_fraction,
            pnu_prefix_length: policy.pnu_prefix_length,
        },
    })
}

async fn pack_lane_state(
    store: &ByPnuServingStore,
    packs: &SectionPacksState,
) -> anyhow::Result<PackLaneState> {
    let (mut generations, mut patches) = (BTreeSet::new(), BTreeSet::new());
    for section in &packs.sections {
        let (listed_generations, listed_patches) = store.list_pack_numbers(&section.name).await?;
        generations.extend(listed_generations);
        patches.extend(listed_patches);
    }
    let lowest_floor = packs
        .sections
        .iter()
        .map(|section| section.patch_floor)
        .min()
        .unwrap_or(0);
    Ok(PackLaneState {
        gold_table: packs.gold_table.clone(),
        format_switch: packs.is_other_format()?,
        reflected_gold_iceberg_snapshot_id: packs.reflected_gold_iceberg_snapshot_id.clone(),
        document_schema_version: packs.document_schema_version.clone(),
        newest_document_schema_version: packs.newest_document_schema_version().to_owned(),
        served_document_schema_versions: packs
            .served_document_schema_versions()
            .into_iter()
            .map(ToOwned::to_owned)
            .collect(),
        served_document_schema_revisions: packs.served_document_schema_revisions(),
        document_count: packs.document_count,
        newest_patch: packs.newest_patch(),
        max_live_patches: packs
            .sections
            .iter()
            .map(|section| packs.patches_of(section).count())
            .max()
            .unwrap_or(0),
        cumulative_changes: packs
            .patches
            .iter()
            .filter(|patch| patch.patch > lowest_floor)
            .map(|patch| patch.upserted + patch.deleted)
            .sum(),
        sections: packs
            .sections
            .iter()
            .map(|section| PackSectionState {
                name: section.name.clone(),
                generation: section.generation,
                patch_floor: section.patch_floor,
            })
            .collect(),
        generations_with_packs: ascending(generations),
        patches_with_packs: ascending(patches),
    })
}

fn ascending(set: BTreeSet<u64>) -> Vec<u64> {
    set.into_iter().collect()
}

/// The Gold head the bake reflects: the newest snapshot whose 시도 all stand at one code version and
/// served parcel edition (`partition_states::settled_head`), so a run
/// that committed some 시도 of a new code or edition is not served half way; the current snapshot
/// of a table committed whole.
async fn current_snapshot(table: lakehouse_domain::TableName) -> anyhow::Result<Option<String>> {
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env()
        .await
        .context("failed to configure the Iceberg catalog")?;
    Ok(
        foundation_publisher_core::partition_states::settled_head(&catalog, table)
            .await?
            .map(|snapshot| snapshot.to_string()),
    )
}

fn write_state(state: &LaneState) -> anyhow::Result<()> {
    write_json(state)?;
    tracing::info!(
        unit = state.unit,
        gold_iceberg_snapshot_id = state.gold_iceberg_snapshot_id.as_deref().unwrap_or("(none)"),
        base_generation = state.published.base_generation,
        patches = state.published.patch_count,
        reflected_gold_iceberg_snapshot_id = %state.published.reflected_gold_iceberg_snapshot_id,
        highest_generation_with_objects = state.generations_with_objects.last().copied().unwrap_or(0),
        "by-PNU serving lane state"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNU: &str = "9999900000100000000";

    fn temporary_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "foundation-platform-by-pnu-state-{label}-{}",
            uuid::Uuid::now_v7()
        ))
    }

    #[tokio::test]
    async fn the_state_reports_the_served_base_as_its_manifest_states_it() -> anyhow::Result<()> {
        let lane = ByPnuLane::Building;
        let root = temporary_root("served");
        let store =
            ByPnuServingStore::open(lane, &ProfileStoreConfig::Local { root: root.clone() })?;
        let policy = by_pnu_serving_patch_policy()?;
        let manifest = serde_json::to_vec(&crate::by_pnu_serving_manifest::ServingManifest {
            schema_version: policy.manifest_schema_version,
            unit: "building-by-pnu".to_owned(),
            base_generation: 3,
            base_object_count: 1,
            document_schema_version: "older.v0".to_owned(),
            gold_table: "gold.building_panel".to_owned(),
            gold_iceberg_snapshot_id: "999990000000000001".to_owned(),
            reflected_gold_iceberg_snapshot_id: "999990000000000001".to_owned(),
            pnu_prefix_length: policy.pnu_prefix_length,
            patches: Vec::new(),
            object_count: 1,
            published_at_utc: "2026-01-01T00:00:00Z".to_owned(),
            verified_rebase: None,
            reflected_gold_snapshot_tag: None,
            section_packs: None,
            hold: None,
        })?;
        let checksum = "a".repeat(64);
        store
            .write_manifest(by_pnu::manifest_key(lane)?, &manifest, &checksum, None)
            .await?;
        // What the per-PNU bakes before the packs left: a base object and one of patch 2.
        for (key, body) in [
            (
                by_pnu::object_key(lane, 3, PNU)?,
                "{\"schema_version\":\"older.v0\"}\n",
            ),
            (
                format!("{}p2/{PNU}.json", by_pnu::generation_prefix(lane, 3)?),
                "{}\n",
            ),
        ] {
            let path = root.join(key);
            std::fs::create_dir_all(path.parent().context("an object's directory")?)?;
            std::fs::write(path, body)?;
        }

        let state = read_state(&store, Some("999990000000000002".to_owned())).await?;
        std::fs::remove_dir_all(&root)?;
        let value = serde_json::to_value(&state)?;
        assert_eq!(value["schema_version"], STATE_SCHEMA_VERSION);
        assert_eq!(
            value["published"]["manifest_schema_version"],
            policy.manifest_schema_version
        );
        assert_eq!(value["published"]["base_generation"], 3);
        assert_eq!(value["published"]["document_schema_version"], "older.v0");
        // The table the served state was baked from, as the manifest names it.
        assert_eq!(value["published"]["gold_table"], "gold.building_panel");
        assert_eq!(
            value["published"]["reflected_gold_iceberg_snapshot_id"],
            "999990000000000001"
        );
        assert_eq!(value["published"]["patch_count"], 0);
        assert_eq!(
            value["published"]["pnu_prefix_length"],
            policy.pnu_prefix_length
        );
        assert_eq!(
            value["policy"]["pnu_prefix_length"],
            by_pnu_serving_patch_policy()?.pnu_prefix_length
        );
        assert_eq!(value["generations_with_objects"], serde_json::json!([3]));
        assert_eq!(value["patches_with_objects"], serde_json::json!([2]));
        assert_eq!(
            value["policy"]["max_patches"],
            by_pnu_serving_patch_policy()?.max_patches
        );
        assert_eq!(
            value["document_schema_version"],
            document_schema_version(lane)
        );
        assert_eq!(
            value["readable_document_schema_versions"][0],
            document_schema_version(lane)
        );
        assert!(
            value["section_packs"].is_null(),
            "an object lane reports no packs"
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_lane_serving_packs_reports_their_state() -> anyhow::Result<()> {
        let lane = ByPnuLane::Building;
        let root = temporary_root("packs");
        let store =
            ByPnuServingStore::open(lane, &ProfileStoreConfig::Local { root: root.clone() })?;
        let mut packs = crate::by_pnu_section_pack_manifest::tests::state(2)?;
        packs.sections[0].generation = 3;
        packs.sections[0].patch_floor = 4;
        // Patch 5 expanded the base's documents to a later version.
        let mut expanding = crate::by_pnu_section_pack_manifest::tests::patch(5, &["9999900000"]);
        expanding.document_schema_version = Some("doc.v3".to_owned());
        packs.patches = vec![
            expanding,
            crate::by_pnu_section_pack_manifest::tests::patch(4, &["9999900000"]),
        ];
        let manifest = serde_json::json!({
            "schema_version": 2, "unit": "building-by-pnu", "base_generation": 1,
            "base_object_count": 2, "document_schema_version": "doc.v2",
            "gold_table": "gold.building_panel", "gold_iceberg_snapshot_id": "999990000000000001",
            "reflected_gold_iceberg_snapshot_id": "999990000000000001", "pnu_prefix_length": 5,
            "patches": [], "object_count": 2, "published_at_utc": "2026-01-01T00:00:00Z",
            "section_packs": packs,
        });
        let checksum = "a".repeat(64);
        store
            .write_manifest(
                by_pnu::manifest_key(lane)?,
                &serde_json::to_vec(&manifest)?,
                &checksum,
                None,
            )
            .await?;
        // An unpublished patch number above the newest one, as a crashed bake leaves it.
        let key =
            crate::r2_layout::by_pnu_packs::pack_key(lane, "documents", 2, Some(7), "9999900000")?;
        std::fs::create_dir_all(root.join(&key).parent().context("a parent")?)?;
        std::fs::write(root.join(&key), b"pack")?;

        let packs_table = manifest["section_packs"]["gold_table"].clone();
        let state = read_state(&store, Some("999990000000000002".to_owned())).await?;
        std::fs::remove_dir_all(&root)?;
        let value = serde_json::to_value(&state)?["section_packs"].clone();
        // The table the packs were baked from, which a takeover's switch compares.
        assert!(packs_table.is_string());
        assert_eq!(value["gold_table"], packs_table);
        assert_eq!(
            value["reflected_gold_iceberg_snapshot_id"],
            "999990000000000001"
        );
        assert_eq!(value["newest_patch"], 5);
        // The section re-baked into generation 3 after patch 4 reads only patch 5.
        assert_eq!(value["max_live_patches"], 1);
        assert_eq!(value["cumulative_changes"], 2);
        assert_eq!(value["sections"][0]["generation"], 3);
        assert_eq!(value["generations_with_packs"], serde_json::json!([2]));
        assert_eq!(value["patches_with_packs"], serde_json::json!([7]));
        assert_eq!(value["document_schema_version"], "doc.v2");
        assert_eq!(value["newest_document_schema_version"], "doc.v3");
        assert_eq!(
            value["served_document_schema_versions"],
            serde_json::json!(["doc.v2", "doc.v3"])
        );
        Ok(())
    }
}
