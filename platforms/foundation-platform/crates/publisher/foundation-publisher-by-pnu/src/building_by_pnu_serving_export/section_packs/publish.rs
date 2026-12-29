//! `publish-<lane>-by-pnu-section-packs`: points a lane's gateway at section packs.
//!
//! The manifest stays one v2 envelope; this command writes its `section_packs` block and leaves
//! every v2 field as it is. Inputs: a directory of pack export summaries of one Gold snapshot.
//!
//! - **base** — the summaries hold base packs of one generation per section. Every section listed
//!   must hold exactly the summaries' packs, every row of the Gold snapshot (the count the
//!   catalog's table metadata records), and a sample of them must read back as the summaries
//!   recorded. The **first** base publish (no `section_packs` yet) also needs the gateway to say it
//!   reads `section_packs`, and the installed bake of the lane to run by itself (else the packs
//!   would stop taking daily changes).
//! - **patch** — the summaries hold patch `m` of every section, each under the generation the lane
//!   serves that section from: exactly the change set's upserts as documents and its deletes as
//!   tombstones. The index section is held to the numbers' own change set (`numbers`), the document
//!   sections to the Gold's; a section with nothing changed holds no pack.
//! - **reflect** — no summaries and an empty change set: the packs already hold the new snapshot,
//!   only the reflected snapshot moves.
//!
//! Every write goes over the version read at the start (compare-and-swap), after the replaced
//! manifest is stored in the history, and pins the Gold snapshot the packs reflect.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context};
use chrono::NaiveDate;
use foundation_publisher_core::partition_states::PartitionStates;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::bake::{summary_schema_version, PackEntry, PackExportSummary};
use super::{numbers, sample};
use crate::by_pnu_gateway_contract::{section_pack_policy, ByPnuLane};
use crate::by_pnu_pack::Pack;
use crate::by_pnu_section_pack_manifest::{PackPatch, PartsRef, SectionPacksState, SectionState};
use crate::by_pnu_serving_manifest::{ServedManifest, ServingManifest, StoredManifest};
use crate::by_pnu_serving_manifest_publish::{self as manifest_publish, gold_table};
use crate::by_pnu_serving_patch_export::{read_key_list, read_pnu_list};
use crate::by_pnu_serving_pins::{self as pins, SnapshotPins};
use crate::by_pnu_serving_store::{local_root, ByPnuServingStore};
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::r2_layout::by_pnu_packs;
use foundation_shared_kernel::settings;

/// Packs re-read per section before a publish.
const SAMPLES_PER_SECTION: usize = 16;
/// The installed release the AWS run task carries (`orchestration/deploy/Dockerfile.aws`).
const INSTALLED_RELEASE: &str = "/opt/foundation-platform/current";

#[derive(Clone, Debug)]
pub struct PublishConfig {
    pub lane: ByPnuLane,
    pub output: ProfileStoreConfig,
    /// The export summaries; none for a reflect, which writes no pack.
    pub summary_dir: Option<PathBuf>,
    pub expected_gold_snapshot: String,
    /// The Gold snapshot's row count as the catalog records it.
    pub gold_record_count: Option<u64>,
    /// The installed release's platform tree, whose job list and AWS contract the first pack
    /// publish reads.
    pub installed_release: PathBuf,
    pub change_set: Option<ChangeSetPaths>,
    /// What the lane's index section is held to; none for a lane of documents alone.
    pub numbers: Option<Numbers>,
    /// The day the Gold snapshot reflects each source dataset through
    /// (`PartitionStates::reflected_editions`).
    pub editions: BTreeMap<String, Option<NaiveDate>>,
    /// What the bake counted (`SectionPacksState::closed_revision`).
    pub closed_revision: Option<u64>,
}

/// The numbers the published Gold pins (`super::numbers`).
#[derive(Clone, Debug)]
pub struct Numbers {
    pub snapshot: String,
    pub record_count: u64,
    /// Their change since the numbers the reflected Gold pins; none for a whole generation.
    pub change: Option<NumbersChange>,
}

#[derive(Clone, Debug)]
pub struct NumbersChange {
    pub reflected_snapshot: String,
    pub paths: ChangeSetPaths,
}

#[derive(Clone, Debug)]
pub struct ChangeSetPaths {
    pub summary: PathBuf,
    pub upserts: PathBuf,
    pub deletes: PathBuf,
}

impl PublishConfig {
    fn from_env(lane: ByPnuLane) -> anyhow::Result<Self> {
        let env =
            |name: &str| -> anyhow::Result<Option<String>> { Ok(settings::one(&lane.env(name))?) };
        let required = |name: &str| -> anyhow::Result<String> {
            env(name)?.with_context(|| format!("{} is required", lane.env(name)))
        };
        ensure!(
            env("CONFIRM_PACK_PUBLISH")?.is_some_and(|value| value.eq_ignore_ascii_case("true")),
            "{} must be true",
            lane.env("CONFIRM_PACK_PUBLISH")
        );
        let change_set = match env("CHANGE_SET_SUMMARY_PATH")? {
            Some(summary) => Some(ChangeSetPaths {
                summary: PathBuf::from(summary),
                upserts: PathBuf::from(required("UPSERT_LIST_PATH")?),
                deletes: PathBuf::from(required("DELETE_LIST_PATH")?),
            }),
            None => None,
        };
        Ok(Self {
            lane,
            output: ProfileStoreConfig::parse(
                env("OUTPUT_STORAGE_DRIVER")?
                    .unwrap_or_else(|| "local".to_owned())
                    .as_str(),
                local_root(env("OUTPUT_ROOT")?),
            )?,
            summary_dir: env("PACK_SUMMARY_DIR")?.map(PathBuf::from),
            expected_gold_snapshot: required("EXPECTED_GOLD_ICEBERG_SNAPSHOT_ID")?,
            gold_record_count: None,
            installed_release: PathBuf::from(
                env("INSTALLED_RELEASE_PATH")?.unwrap_or_else(|| INSTALLED_RELEASE.to_owned()),
            ),
            change_set,
            numbers: None,
            editions: BTreeMap::new(),
            closed_revision: env("CLOSED_REVISION")?
                .map(|revision| {
                    revision
                        .parse()
                        .context("CLOSED_REVISION is a whole number")
                })
                .transpose()?,
        })
    }

    /// The day the published Gold reflects each source dataset through.
    async fn read_editions(&self) -> anyhow::Result<BTreeMap<String, Option<NaiveDate>>> {
        let gold = pins::parse_snapshot(&self.expected_gold_snapshot)?;
        let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
        let past = pins::past_of(&catalog, gold_table(self.lane), gold).await?;
        Ok(PartitionStates::of(&past)?.reflected_editions())
    }

    /// The numbers the published Gold pins, and their change set when the publish names one.
    async fn read_numbers(&self, store: &ByPnuServingStore) -> anyhow::Result<Option<Numbers>> {
        let lane = self.lane;
        let Some(table) = numbers::table(lane)? else {
            return Ok(None);
        };
        let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
        let pinned = |gold: String| {
            let catalog = &catalog;
            async move {
                numbers::pinned_by(catalog, lane, &gold)
                    .await?
                    .map(|snapshot| snapshot.to_string())
                    .with_context(|| {
                        format!(
                            "Gold snapshot {gold} was built before it read {}",
                            table.table_name
                        )
                    })
            }
        };
        let snapshot = pinned(self.expected_gold_snapshot.clone()).await?;
        let change = match settings::one(&lane.env("INDEX_CHANGE_SET_SUMMARY_PATH"))? {
            None => None,
            Some(summary) => {
                let list = |name: &str| -> anyhow::Result<PathBuf> {
                    Ok(PathBuf::from(
                        settings::one(&lane.env(name))?
                            .with_context(|| format!("{} is required", lane.env(name)))?,
                    ))
                };
                let served = super::bake::served_state(lane, store)
                    .await?
                    .context("a change set of the numbers goes over published section packs")?;
                Some(NumbersChange {
                    reflected_snapshot: pinned(served.reflected_gold_iceberg_snapshot_id).await?,
                    paths: ChangeSetPaths {
                        summary: PathBuf::from(summary),
                        upserts: list("INDEX_UPSERT_LIST_PATH")?,
                        deletes: list("INDEX_DELETE_LIST_PATH")?,
                    },
                })
            }
        };
        Ok(Some(Numbers {
            record_count: sample::record_count(table.table_name, &snapshot).await?,
            snapshot,
            change,
        }))
    }
}

/// Runs the publish against the lane's public gateway.
///
/// # Errors
/// Refuses on any failed gate; the manifest is then unchanged.
pub async fn run(lane: ByPnuLane) -> anyhow::Result<()> {
    super::sections::check_contract_sections(lane)?;
    let mut config = PublishConfig::from_env(lane)?;
    config.gold_record_count =
        Some(sample::gold_record_count(lane, &config.expected_gold_snapshot).await?);
    let store = ByPnuServingStore::open(lane, &config.output)?;
    config.numbers = config.read_numbers(&store).await?;
    config.editions = config.read_editions().await?;
    let gateway = format!("https://{}", lane.worker_hostname()?);
    // Read before the switch, so nothing after it can fail the command.
    let written = match &config.summary_dir {
        Some(dir) => read_summaries(lane, dir, &config.expected_gold_snapshot)?
            .into_iter()
            .flat_map(|summary| summary.packs)
            .filter_map(|pack| pack.path)
            .collect(),
        None => BTreeSet::new(),
    };
    let state = publish(&config, &store, &gateway).await?;
    // Only what the doors read is warmed: the hostname answers from the edition in service.
    let warmed = if store.is_in_service().await? {
        super::warm::after_publish(lane, &written).await
    } else {
        super::warm::Warmed::default()
    };
    tracing::info!(
        heads_warmed = warmed.heads_warmed,
        heads_unwarmed = warmed.heads_unwarmed,
        failures = ?warmed.failures,
        lane = lane.unit(),
        "served pack heads warmed through the live hostname"
    );
    // The bake lane reads it into its findings, which the heads_warm check judges (findings.py).
    if let Some(path) = settings::one(&lane.env("PACK_WARM_REPORT_PATH"))? {
        std::fs::write(&path, serde_json::to_vec(&warmed)?)
            .with_context(|| format!("cannot write the warm report {path}"))?;
    }
    tracing::info!(
        reflected_gold_iceberg_snapshot_id = %state.reflected_gold_iceberg_snapshot_id,
        document_count = state.document_count,
        patches = state.patches.len(),
        lane = lane.unit(),
        "section packs published"
    );
    Ok(())
}

/// Publishes what the summaries name, after every gate.
///
/// # Errors
/// Refuses on any failed gate; the manifest is then unchanged.
pub async fn publish(
    config: &PublishConfig,
    store: &ByPnuServingStore,
    gateway_base_url: &str,
) -> anyhow::Result<SectionPacksState> {
    let stored = if config.lane.pack_lane().is_some() && !store.has_manifest().await? {
        None
    } else {
        Some(store.read_manifest().await.with_context(|| {
            format!(
                "the {} lane has no readable manifest; packs are published over a served lane",
                config.lane.unit()
            )
        })?)
    };
    let live = match &stored {
        Some((bytes, _)) => ServedManifest::parse(config.lane, bytes)
            .context("the live manifest cannot be read; refusing to replace it")?,
        // A pack-only lane's first publish writes its first manifest.
        None => pack_only_envelope(config)?,
    };
    if let Some(hold) = &live.hold {
        bail!(
            "the {} lane is {hold}; nothing was published",
            config.lane.unit()
        );
    }
    // A whole generation names the documents the edge probe asks this lane for.
    let mut named = Vec::new();
    let mut state = match &config.summary_dir {
        None => reflected(config, &live)?,
        Some(dir) => {
            let summaries = read_summaries(config.lane, dir, &config.expected_gold_snapshot)?;
            match summaries[0].patch {
                None => {
                    let candidates = summaries
                        .iter()
                        .flat_map(|summary| summary.equality.sample_candidates.iter().cloned())
                        .collect();
                    let size = section_pack_policy()?.gate_sample.size;
                    named = sample::ranked_sample(candidates, size)?;
                    base(config, store, &live, &summaries, gateway_base_url).await?
                }
                Some(patch) => patched(config, store, &live, &summaries, patch).await?,
            }
        }
    };
    // A dataset that cannot be dated now was still reflected through the day the live state says.
    state.reflected_editions = config
        .editions
        .iter()
        .filter_map(|(dataset, day)| {
            let day = day.or_else(|| state.reflected_editions.get(dataset).copied())?;
            Some((dataset.clone(), day))
        })
        .collect();
    // Never the live state's: what another Gold left out says nothing of this one.
    state.closed_revision = config.closed_revision;
    let published_at_utc = manifest_publish::now();
    let snapshot_pins = SnapshotPins::for_output(&config.output).await?;
    state.reflected_gold_snapshot_tag = Some(
        pins::pin(
            &snapshot_pins,
            config.lane,
            gold_table(config.lane),
            &state.reflected_gold_iceberg_snapshot_id,
            &published_at_utc,
        )
        .await?,
    );
    numbers::pin(
        &snapshot_pins,
        config.lane,
        &state.reflected_gold_iceberg_snapshot_id,
        &published_at_utc,
    )
    .await?;
    // Before the manifest: a sample that cannot be written stops the publish with nothing moved.
    if !named.is_empty() {
        let body = serde_json::to_vec(&serde_json::json!({ "sample": named }))?;
        let checksum = format!("{:x}", Sha256::digest(&body));
        let published = published_at_utc.replace(['-', ':'], "");
        let key = crate::r2_layout::by_pnu::gate_sample_key(config.lane, &published, &checksum);
        store.write_gate_sample(&key, &body, &checksum).await?;
    }
    let manifest = with_packs(&live, state.clone(), published_at_utc)?;
    let body = manifest.to_bytes()?;
    let stored = stored.map(|(bytes, version)| StoredManifest {
        manifest: live,
        bytes,
        version,
    });
    if let Some(stored) = &stored {
        manifest_publish::keep_before_change(store, stored, &body).await?;
    }
    if let Err(error) = manifest_publish::commit(store, stored.as_ref(), &body).await {
        // A write whose answer was lost after it landed is a success; anything else is not, and
        // the new pin stays until the next publish releases it.
        match store.read_manifest().await {
            Ok((now_live, _)) if now_live == body => {
                tracing::warn!(error = %format!("{error:#}"), "the manifest write reported a failure but it is live");
            }
            _ => return Err(error),
        }
    }
    manifest_publish::release_behind_live(store, &snapshot_pins).await;
    Ok(state)
}

/// The v2 envelope a pack-only lane's first manifest carries: no object was ever
/// written, so it names a base generation of none (`object_count` 0) at the snapshot being
/// published, and only its `section_packs` block serves. The lane's Worker never reads objects.
///
/// # Errors
/// Refuses a lane with an object path, and a publish that is not of a base.
fn pack_only_envelope(config: &PublishConfig) -> anyhow::Result<ServedManifest> {
    ensure!(
        config.lane.pack_lane().is_some() && config.summary_dir.is_some(),
        "only a pack-only lane's first base publish writes a manifest where none is"
    );
    let snapshot = config.expected_gold_snapshot.clone();
    Ok(ServedManifest {
        unit: config.lane.unit().to_owned(),
        base_generation: 1,
        base_object_count: 0,
        document_schema_version: manifest_publish::document_schema_version(config.lane).to_owned(),
        gold_table: gold_table(config.lane).to_string(),
        gold_iceberg_snapshot_id: snapshot.clone(),
        reflected_gold_iceberg_snapshot_id: snapshot,
        pnu_prefix_length: crate::by_pnu_gateway_contract::by_pnu_serving_patch_policy()?
            .pnu_prefix_length,
        patches: Vec::new(),
        object_count: 0,
        published_at_utc: manifest_publish::now(),
        reflected_gold_snapshot_tag: None,
        section_packs: None,
        hold: None,
    })
}

/// The live manifest with a new `section_packs` block; every other field unchanged.
fn with_packs(
    live: &ServedManifest,
    state: SectionPacksState,
    published_at_utc: String,
) -> anyhow::Result<ServingManifest> {
    Ok(ServingManifest {
        schema_version: crate::by_pnu_gateway_contract::by_pnu_serving_patch_policy()?
            .manifest_schema_version,
        unit: live.unit.clone(),
        base_generation: live.base_generation,
        base_object_count: live.base_object_count,
        document_schema_version: live.document_schema_version.clone(),
        gold_table: live.gold_table.clone(),
        gold_iceberg_snapshot_id: live.gold_iceberg_snapshot_id.clone(),
        reflected_gold_iceberg_snapshot_id: live.reflected_gold_iceberg_snapshot_id.clone(),
        pnu_prefix_length: live.pnu_prefix_length,
        patches: live.patches.clone(),
        object_count: live.object_count,
        published_at_utc,
        verified_rebase: None,
        reflected_gold_snapshot_tag: live.reflected_gold_snapshot_tag.clone(),
        section_packs: Some(state),
        hold: None,
    })
}

/// Every `*.json` file of `dir`, sorted.
fn summary_paths(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut paths = std::fs::read_dir(dir)
        .with_context(|| format!("failed to read {}", dir.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    paths.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
    paths.sort();
    Ok(paths)
}

/// Every `*.json` export summary of the directory, all of one snapshot and one patch.
fn read_summaries(
    lane: ByPnuLane,
    dir: &Path,
    expected_snapshot: &str,
) -> anyhow::Result<Vec<PackExportSummary>> {
    let paths = summary_paths(dir)?;
    let mut summaries = Vec::with_capacity(paths.len());
    for path in &paths {
        let summary: PackExportSummary = serde_json::from_slice(&std::fs::read(path)?)
            .with_context(|| format!("{} is not a pack export summary", path.display()))?;
        ensure!(
            summary.schema_version == summary_schema_version(lane),
            "{} is a {} summary",
            path.display(),
            summary.schema_version
        );
        ensure!(
            summary.gold_table == gold_table(lane)
                && summary.gold_iceberg_snapshot_id == expected_snapshot
                && summary.document_schema_version
                    == manifest_publish::document_schema_version(lane),
            "{} is of {} snapshot {} ({}), not of {} snapshot {expected_snapshot} as baked now",
            path.display(),
            summary.gold_table,
            summary.gold_iceberg_snapshot_id,
            summary.document_schema_version,
            gold_table(lane)
        );
        summaries.push(summary);
    }
    ensure!(
        !summaries.is_empty(),
        "{} holds no pack export summary",
        dir.display()
    );
    ensure!(
        summaries
            .iter()
            .all(|summary| summary.patch == summaries[0].patch),
        "the summaries mix base packs and patches, or patches of different numbers"
    );
    Ok(summaries)
}

/// Per section: its generation and its packs, from every summary. A patch's sections each carry
/// their own generation.
pub(super) fn packs_by_section(
    lane: ByPnuLane,
    summaries: &[PackExportSummary],
) -> anyhow::Result<BTreeMap<String, (u64, Vec<PackEntry>)>> {
    let mut by_section: BTreeMap<String, (u64, Vec<PackEntry>)> = BTreeMap::new();
    let mut keys = BTreeSet::new();
    for summary in summaries {
        for pack in &summary.packs {
            let parsed = by_pnu_packs::parse_pack_key(lane, &pack.key)
                .with_context(|| format!("{} is not a {} pack key", pack.key, lane.unit()))?;
            ensure!(
                parsed.section == pack.section
                    && parsed.unit == pack.unit
                    && parsed.patch == summary.patch
                    && parsed.generation == summary.generation_of(&pack.section),
                "summary entry {} disagrees with its own key",
                pack.key
            );
            ensure!(
                keys.insert(pack.key.clone()),
                "two summaries name {}",
                pack.key
            );
            let generation = summary.generation_of(&pack.section);
            let entry = by_section
                .entry(pack.section.clone())
                .or_insert((generation, Vec::new()));
            ensure!(
                entry.0 == generation,
                "section {} is in two generations across the summaries",
                pack.section
            );
            entry.1.push(pack.clone());
        }
    }
    Ok(by_section)
}

/// The listing of each section's directory holds exactly the summaries' packs, and a sample of
/// them reads back as recorded.
async fn verify_packs(
    store: &ByPnuServingStore,
    section: &str,
    generation: u64,
    patch: Option<u64>,
    packs: &[PackEntry],
    snapshot: &str,
) -> anyhow::Result<()> {
    let listed = store.list_pack_keys(section, generation, patch).await?;
    let named = packs
        .iter()
        .map(|pack| pack.key.clone())
        .collect::<BTreeSet<_>>();
    ensure!(
        listed == named,
        "section {section} generation {generation} patch {patch:?} lists {} packs but the \
         summaries name {}; a shard is missing or foreign packs crept in",
        listed.len(),
        named.len()
    );
    let step = packs.len().div_ceil(SAMPLES_PER_SECTION).max(1);
    for pack in packs.iter().step_by(step) {
        let bytes = store.read_bytes(&pack.key).await?;
        ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == pack.sha256,
            "{} holds bytes other than its summary recorded",
            pack.key
        );
        let read = Pack::read(&bytes).with_context(|| format!("{} does not read", pack.key))?;
        ensure!(
            read.header.section == section
                && read.header.unit == pack.unit
                && read.header.generation == generation
                && read.header.patch == patch
                && read.header.gold_iceberg_snapshot_id == snapshot
                && read.header.document_count == pack.documents
                && read.header.tombstone_count == pack.tombstones,
            "{}'s header disagrees with its summary",
            pack.key
        );
    }
    Ok(())
}

async fn base(
    config: &PublishConfig,
    store: &ByPnuServingStore,
    live: &ServedManifest,
    summaries: &[PackExportSummary],
    gateway_base_url: &str,
) -> anyhow::Result<SectionPacksState> {
    let expected = config
        .gold_record_count
        .context("a base publish holds every section to the Gold row count the catalog records")?;
    let snapshot = config.expected_gold_snapshot.as_str();
    for summary in summaries {
        ensure!(
            summary.gold_record_count.is_none_or(|count| count == expected),
            "a bake scanned a Gold snapshot of {:?} rows by its manifests, but the catalog records \
             {expected}",
            summary.gold_record_count
        );
    }
    let by_section = packs_by_section(config.lane, summaries)?;
    let lane_packs = config.lane.section_packs()?;
    let contract = &lane_packs.sections;
    // The documents are the Gold's rows, the index's entries the numbers'.
    let owed = |section: &str| -> anyhow::Result<u64> {
        if lane_packs.is_index(section) {
            Ok(index_numbers(config)?.record_count)
        } else {
            Ok(expected)
        }
    };
    let mut units: Option<BTreeSet<String>> = None;
    for (section, (generation, packs)) in &by_section {
        let documents: u64 = packs.iter().map(|pack| pack.documents).sum();
        let rows = owed(section)?;
        ensure!(
            documents == rows && packs.iter().all(|pack| pack.tombstones == 0),
            "section {section} holds {documents} documents but its table holds {rows} rows"
        );
        // The `places` index is packed by PNU, the documents by place.
        if !lane_packs.is_index(section) {
            let these = packs
                .iter()
                .map(|pack| pack.unit.clone())
                .collect::<BTreeSet<_>>();
            ensure!(
                units.as_ref().is_none_or(|units| *units == these),
                "section {section} covers other legal dongs than the other sections"
            );
            units = Some(these);
        }
        let (generations, _) = store.list_pack_numbers(section).await?;
        ensure!(
            generations.last() == Some(generation),
            "section {section} generation {generation} is not above every generation holding \
             packs ({generations:?})"
        );
        verify_packs(store, section, *generation, None, packs, snapshot).await?;
    }
    let pack_count = |section: &str| -> anyhow::Result<u64> {
        Ok(u64::try_from(
            by_section.get(section).map_or(0, |(_, packs)| packs.len()),
        )?)
    };
    let parts = write_parts_indexes(config.lane, store, summaries, &by_section).await?;
    let section_state = |name: &str, patch_floor: u64| -> anyhow::Result<SectionState> {
        let (generation, _) = by_section
            .get(name)
            .with_context(|| format!("no summary holds section {name}"))?;
        Ok(SectionState {
            name: name.to_owned(),
            generation: *generation,
            gold_iceberg_snapshot_id: snapshot.to_owned(),
            document_count: owed(name)?,
            pack_count: pack_count(name)?,
            patch_floor,
            parts: parts.get(name).cloned(),
        })
    };
    let policy = section_pack_policy()?;
    match &live.section_packs {
        None => {
            ensure!(
                by_section
                    .keys()
                    .eq(contract.iter().collect::<BTreeSet<_>>()),
                "the first pack publish carries every contract section {contract:?}"
            );
            let generation = by_section
                .values()
                .next()
                .map_or(0, |(generation, _)| *generation);
            ensure!(
                by_section.values().all(|(g, _)| *g == generation),
                "the first pack publish is one generation of every section"
            );
            require_scheduled_pack_bake(config.lane, &config.installed_release)?;
            let mut state = SectionPacksState {
                schema_version: policy.manifest_section_packs_schema_version,
                format_version: policy.format_version,
                unit_prefix_length: policy.unit_prefix_length,
                document_schema_version: manifest_publish::document_schema_version(config.lane)
                    .to_owned(),
                document_schema_revision: manifest_publish::document_schema_revision(config.lane),
                gold_table: gold_table(config.lane).to_string(),
                reflected_gold_iceberg_snapshot_id: snapshot.to_owned(),
                reflected_gold_snapshot_tag: None,
                reflected_editions: BTreeMap::new(),
                closed_revision: None,
                document_count: expected,
                sections: contract
                    .iter()
                    .map(|name| section_state(name, 0))
                    .collect::<anyhow::Result<_>>()?,
                patches: Vec::new(),
            };
            state.schema_version = state.schema_version_for_sections()?;
            manifest_publish::require_gateway_reads(
                config.lane,
                gateway_base_url,
                state.schema_version,
            )
            .await?;
            Ok(state)
        }
        Some(current) => {
            let whole = by_section
                .keys()
                .eq(contract.iter().collect::<BTreeSet<_>>());
            let at_reflected = snapshot == current.reflected_gold_iceberg_snapshot_id;
            ensure!(
                whole || at_reflected,
                "a section re-baked alone must be of the reflected snapshot {}; a new snapshot \
                 re-bakes every section",
                current.reflected_gold_iceberg_snapshot_id
            );
            // A re-baked section holds every patch so far: of the reflected snapshot when alone,
            // of a newer one when every section is re-baked (then no patch stays).
            let floor = current.newest_patch();
            let mut next = current.clone();
            // Every summary is of the schema this release bakes (read_summaries). A whole
            // generation replaces every document and folds every patch, so the state records that
            // schema; a section re-baked alone leaves the others' documents, so it must be of the
            // recorded one. Until 2026-10-29 the replaced generation's record was kept: parcel g6
            // and public-auction g2 served v2 documents under a v1 record (2026-10-28).
            let baked = manifest_publish::document_schema_version(config.lane);
            if whole {
                baked.clone_into(&mut next.document_schema_version);
                next.document_schema_revision =
                    manifest_publish::document_schema_revision(config.lane);
                // A whole generation is of the lane's table: after a takeover's switch the packs
                // name the versions table, so the next bake patches it.
                next.gold_table = gold_table(config.lane).to_string();
                // And of this release's pack format and sections: the switch from another format
                // replaces every pack, and a section the contract added
                // (the parcel lane's `places`) joins in contract order.
                next.format_version = policy.format_version;
                next.unit_prefix_length = policy.unit_prefix_length;
                next.sections = contract
                    .iter()
                    .map(|name| {
                        current
                            .sections
                            .iter()
                            .find(|section| &section.name == name)
                            .cloned()
                            .map_or_else(|| section_state(name, 0), Ok)
                    })
                    .collect::<anyhow::Result<_>>()?;
            } else {
                same_table(config.lane, current)?;
                ensure!(
                    baked == current.document_schema_version,
                    "a section re-baked alone under {baked} would serve beside {} documents; a new \
                     schema re-bakes every section",
                    current.document_schema_version
                );
                // A section re-baked alone under another revision of the same name serves beside
                // the others' documents: the base no longer holds one revision, so its record is
                // unknown rather than wrong.
                if next.document_schema_revision
                    != manifest_publish::document_schema_revision(config.lane)
                {
                    next.document_schema_revision = None;
                }
            }
            for section in &mut next.sections {
                if by_section.contains_key(&section.name) {
                    ensure!(
                        by_section[&section.name].0 > section.generation,
                        "section {} generation may only move forward from {}",
                        section.name,
                        section.generation
                    );
                    *section = section_state(&section.name, floor)?;
                }
            }
            let lowest = next
                .sections
                .iter()
                .map(|s| s.patch_floor)
                .min()
                .unwrap_or(0);
            next.patches.retain(|patch| patch.patch > lowest);
            if !at_reflected {
                next.reflected_gold_iceberg_snapshot_id = snapshot.to_owned();
                next.document_count = expected;
            }
            ensure!(
                next.document_count == expected,
                "the packs answer for {} PNUs but the re-baked sections hold {expected}",
                next.document_count
            );
            next.reflected_gold_snapshot_tag = None;
            // A generation that cuts dongs needs a gateway that reads the parted block; one the
            // lane already serves it from has been asked before.
            let version = next.schema_version_for_sections()?;
            if version != current.schema_version {
                manifest_publish::require_gateway_reads(config.lane, gateway_base_url, version)
                    .await?;
            }
            next.schema_version = version;
            Ok(next)
        }
    }
}

/// Writes each baked section's parts index: the dongs the bake's summaries cut
/// into more than one part, create-only under the section generation, and returns what the
/// manifest names of each. A section none of whose dongs is cut has no index.
///
/// # Errors
/// Refuses summaries that disagree on a dong's part count, and a write that fails or would
/// replace other bytes.
pub(super) async fn write_parts_indexes(
    lane: ByPnuLane,
    store: &ByPnuServingStore,
    summaries: &[PackExportSummary],
    by_section: &BTreeMap<String, (u64, Vec<PackEntry>)>,
) -> anyhow::Result<BTreeMap<String, PartsRef>> {
    let mut counts: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    for summary in summaries {
        for (section, cut) in &summary.parts {
            let section_counts = counts.entry(section.clone()).or_default();
            for (dong, count) in cut {
                if let Some(earlier) = section_counts.insert(dong.clone(), *count) {
                    ensure!(
                        earlier == *count,
                        "two summaries cut {section} dong {dong} into {earlier} and {count} parts"
                    );
                }
            }
        }
    }
    ensure!(
        counts
            .keys()
            .all(|section| by_section.contains_key(section)),
        "a summary cuts a section no summary bakes"
    );
    let mut named = BTreeMap::new();
    for (section, (generation, packs)) in by_section {
        let section = section.clone();
        let parts = by_pnu_packs::Parts::new(counts.remove(&section).unwrap_or_default())?;
        // Every part a summary wrote is one the index names, and the other way round no part
        // beyond the count exists.
        for pack in packs {
            let dong = by_pnu_packs::dong_of(&pack.unit);
            ensure!(
                parts.units_of_dong(dong)?.contains(&pack.unit),
                "pack {} is not a unit of dong {dong} as the parts index cuts it",
                pack.key
            );
        }
        if parts.counts().is_empty() {
            continue;
        }
        let file = by_pnu_packs::PartsIndexFile::new(lane, &section, *generation, &parts)?;
        let mut body = serde_json::to_vec(&file)?;
        body.push(b'\n');
        let sha256 = format!("{:x}", Sha256::digest(&body));
        let (key, _) = store
            .write_parts_index_create_only(&section, *generation, &body, &sha256)
            .await?;
        named.insert(
            section,
            PartsRef {
                key,
                sha256,
                parted_units: u64::try_from(parts.counts().len())?,
            },
        );
    }
    Ok(named)
}

/// The first pack publish only over a lane whose bake runs by itself (runbook 7절): in the installed
/// release, the AWS lane that bakes this one (`run-by-pnu-bake` with its `LANE`) is not paused and
/// its job is started by its inputs or its schedule, read where SSOT item 5 says them once (the
/// job's `started_by`, the lane's `paused`). Otherwise the packs the lane then serves would stop
/// taking daily changes.
///
/// # Errors
/// Refuses an unreadable release, a lane no AWS lane bakes, a paused bake and a bake no inputs or
/// schedule start.
pub fn require_scheduled_pack_bake(lane: ByPnuLane, release: &Path) -> anyhow::Result<()> {
    let read = |file: &str| -> anyhow::Result<serde_json::Value> {
        let path = release.join(file);
        let bytes =
            std::fs::read(&path).with_context(|| format!("failed to read {}", path.display()))?;
        serde_json::from_slice(&bytes).with_context(|| format!("{} is not JSON", path.display()))
    };
    let contract = read("config/aws-platform.contract.json")?;
    let jobs = read("orchestration/jobs.v1.json")?;
    let (job, bake) = contract
        .pointer("/collect/lanes")
        .and_then(serde_json::Value::as_object)
        .and_then(|lanes| {
            lanes.iter().find(|(_, bake)| {
                bake["command"] == "run-by-pnu-bake" && bake["environment"]["LANE"] == lane.name()
            })
        })
        .with_context(|| format!("no AWS lane of {} bakes {}", release.display(), lane.name()))?;
    ensure!(
        bake["paused"] != true,
        "the bake {job} of {} is paused ({}): packs published now would stop taking daily changes",
        lane.name(),
        bake["paused_reason"]
    );
    let started_by = jobs["aws_jobs"]
        .as_array()
        .and_then(|jobs| jobs.iter().find(|entry| entry["id"] == job.as_str()))
        .and_then(|entry| entry["started_by"].as_str())
        .with_context(|| {
            format!(
                "the job list of {} declares no job {job}",
                release.display()
            )
        })?;
    ensure!(
        matches!(started_by, "inputs" | "schedule"),
        "the bake {job} of {} is started by {started_by}, not by its inputs or a schedule: packs \
         published now would stop taking daily changes",
        lane.name()
    );
    Ok(())
}

#[derive(Deserialize)]
struct ChangeSetSummary {
    quality_metrics: ChangeSetCounts,
    input: ChangeSetInput,
}

#[derive(Deserialize)]
struct ChangeSetCounts {
    new_count: u64,
    upsert_count: u64,
    delete_count: u64,
}

#[derive(Deserialize)]
struct ChangeSetInput {
    baseline_snapshot_id: String,
    current_snapshot_id: String,
}

/// A change set the publish checked.
struct Changes {
    new: u64,
    upserts: BTreeSet<String>,
    deletes: BTreeSet<String>,
}

impl Changes {
    fn is_empty(&self) -> bool {
        self.upserts.is_empty() && self.deletes.is_empty()
    }
}

/// The numbers a lane with an index section is held to.
fn index_numbers(config: &PublishConfig) -> anyhow::Result<&Numbers> {
    config.numbers.as_ref().with_context(|| {
        format!(
            "the {} lane's index section is held to the numbers its Gold pins, and none are given",
            config.lane.unit()
        )
    })
}

/// The change set of the documents, and of the numbers for a lane with an index section.
fn change_sets(
    config: &PublishConfig,
    current: &SectionPacksState,
) -> anyhow::Result<(Changes, Option<Changes>)> {
    let paths = config.change_set.as_ref().with_context(|| {
        format!(
            "a pack patch or reflect names its change set ({})",
            config.lane.env("CHANGE_SET_SUMMARY_PATH")
        )
    })?;
    let documents = change_set(
        config.lane,
        paths,
        &current.reflected_gold_iceberg_snapshot_id,
        &config.expected_gold_snapshot,
        read_key_list,
    )?;
    if numbers::table(config.lane)?.is_none() {
        return Ok((documents, None));
    }
    let numbers = index_numbers(config)?;
    let change = numbers.change.as_ref().with_context(|| {
        format!(
            "a pack patch or reflect names the change set of its numbers ({})",
            config.lane.env("INDEX_CHANGE_SET_SUMMARY_PATH")
        )
    })?;
    let changes = change_set(
        config.lane,
        &change.paths,
        &change.reflected_snapshot,
        &numbers.snapshot,
        read_pnu_list,
    )?;
    Ok((documents, Some(changes)))
}

/// The change set as the publish checks it: its counts and lists agree, and it goes from the
/// snapshot the packs reflect to the one being published. `read` reads its lists: of documents or
/// of numbers.
fn change_set(
    lane: ByPnuLane,
    paths: &ChangeSetPaths,
    reflected: &str,
    snapshot: &str,
    read: impl Fn(ByPnuLane, &Path) -> anyhow::Result<BTreeSet<String>>,
) -> anyhow::Result<Changes> {
    let change: ChangeSetSummary = serde_json::from_slice(&std::fs::read(&paths.summary)?)
        .context("the change set summary does not parse")?;
    let upserts = read(lane, &paths.upserts)?;
    let deletes = read(lane, &paths.deletes)?;
    ensure!(
        change.input.baseline_snapshot_id == reflected
            && change.input.current_snapshot_id == snapshot,
        "the change set goes from {} to {}, but the packs reflect {reflected} and the publish is \
         of {snapshot}",
        change.input.baseline_snapshot_id,
        change.input.current_snapshot_id
    );
    ensure!(
        change.quality_metrics.upsert_count == u64::try_from(upserts.len())?
            && change.quality_metrics.delete_count == u64::try_from(deletes.len())?
            && change.quality_metrics.new_count <= change.quality_metrics.upsert_count
            && upserts.is_disjoint(&deletes),
        "the change set summary disagrees with its lists"
    );
    Ok(Changes {
        new: change.quality_metrics.new_count,
        upserts,
        deletes,
    })
}

/// Refuses to patch, reflect or re-bake one section of packs baked from another table than the
/// lane's: no change set spans two tables, so only a whole generation follows a takeover's
/// switch.
pub(super) fn same_table(lane: ByPnuLane, current: &SectionPacksState) -> anyhow::Result<()> {
    ensure!(
        current.gold_table == gold_table(lane),
        "the {} packs serve documents of {}; only a whole generation of {} follows them (a \
         takeover's switch)",
        lane.unit(),
        current.gold_table,
        gold_table(lane)
    );
    Ok(())
}

/// An empty change set: nothing to bake, the packs now reflect the new snapshot.
fn reflected(config: &PublishConfig, live: &ServedManifest) -> anyhow::Result<SectionPacksState> {
    let current = live
        .section_packs
        .as_ref()
        .context("a pack reflect needs published section packs")?;
    let (documents, numbers) = change_sets(config, current)?;
    for changes in [Some(&documents), numbers.as_ref()].into_iter().flatten() {
        ensure!(
            changes.is_empty(),
            "the change set holds {} upserts and {} deletes; without {} a publish only reflects an \
             empty change set",
            changes.upserts.len(),
            changes.deletes.len(),
            config.lane.env("PACK_SUMMARY_DIR")
        );
    }
    same_table(config.lane, current)?;
    let mut next = current.clone();
    next.reflected_gold_iceberg_snapshot_id = config.expected_gold_snapshot.clone();
    next.reflected_gold_snapshot_tag = None;
    answers_for_every_gold_row(config, &next)?;
    Ok(next)
}

async fn patched(
    config: &PublishConfig,
    store: &ByPnuServingStore,
    live: &ServedManifest,
    summaries: &[PackExportSummary],
    patch: u64,
) -> anyhow::Result<SectionPacksState> {
    let current = live
        .section_packs
        .as_ref()
        .context("a pack patch needs published section packs")?;
    let (documents, numbers) = change_sets(config, current)?;
    let snapshot = config.expected_gold_snapshot.as_str();
    // A patch is baked under this release's document schema; it may go over documents of another
    // only when this one expands it, since those stay served beside it.
    let baked = manifest_publish::document_schema_version(config.lane);
    let readable = manifest_publish::readable_document_schema_versions(config.lane);
    let unread = current
        .served_document_schema_versions()
        .into_iter()
        .filter(|served| !readable.contains(served))
        .collect::<Vec<_>>();
    ensure!(
        unread.is_empty(),
        "the packs serve {unread:?} documents, which this release's {baked} does not expand \
         (it reads {readable:?}); a schema change that expands nothing is a new generation (full \
         bake), not a patch"
    );
    ensure!(
        !(documents.is_empty() && numbers.as_ref().is_none_or(Changes::is_empty)),
        "an empty change set writes no patch"
    );
    let mut used = BTreeSet::new();
    for section in &current.sections {
        used.extend(store.list_pack_numbers(&section.name).await?.1);
    }
    ensure!(
        patch > current.newest_patch() && used.last().is_none_or(|last| *last <= patch),
        "patch {patch} is not above every patch number in use ({used:?}, newest published {})",
        current.newest_patch()
    );
    let by_section = packs_by_section(config.lane, summaries)?;
    let lane_packs = config.lane.section_packs()?;
    let mut units: Option<BTreeSet<String>> = None;
    let mut index_units = BTreeMap::new();
    for section in &current.sections {
        let is_index = lane_packs.is_index(&section.name);
        let changes = if is_index {
            numbers
                .as_ref()
                .context("an index section has a change set of numbers")?
        } else {
            &documents
        };
        // A section nothing changed in wrote no pack, so no summary names it.
        let nothing = (section.generation, Vec::new());
        let (generation, packs) = by_section.get(&section.name).unwrap_or(&nothing);
        ensure!(
            *generation == section.generation,
            "patch {patch} of {} was baked under generation {generation}, the section serves {}",
            section.name,
            section.generation
        );
        let mut held = BTreeSet::new();
        let mut tombstones = 0_u64;
        for pack in packs {
            held.extend(pack.keys.iter().cloned());
            tombstones += pack.tombstones;
        }
        let changed = changes
            .upserts
            .union(&changes.deletes)
            .cloned()
            .collect::<BTreeSet<_>>();
        ensure!(
            held == changed
                && tombstones == u64::try_from(changes.deletes.len())?
                && packs.iter().map(|p| p.documents).sum::<u64>()
                    == u64::try_from(changes.upserts.len())?,
            "patch {patch} of {} does not hold exactly the change set: a document for every \
             upsert, a tombstone for every delete, nothing else",
            section.name
        );
        let these = packs
            .iter()
            .map(|pack| pack.unit.clone())
            .collect::<BTreeSet<_>>();
        if is_index {
            index_units.insert(section.name.clone(), these.into_iter().collect());
        } else {
            ensure!(
                units.as_ref().is_none_or(|units| *units == these),
                "patch {patch} covers other legal dongs in section {}",
                section.name
            );
            units = Some(these);
        }
        verify_packs(
            store,
            &section.name,
            *generation,
            Some(patch),
            packs,
            snapshot,
        )
        .await?;
    }
    same_table(config.lane, current)?;
    let mut next = current.clone();
    next.patches.insert(
        0,
        PackPatch {
            patch,
            gold_iceberg_snapshot_id: snapshot.to_owned(),
            upserted: u64::try_from(documents.upserts.len())?,
            deleted: u64::try_from(documents.deletes.len())?,
            units: units.unwrap_or_default().into_iter().collect(),
            index_units,
            document_schema_version: (baked != current.document_schema_version)
                .then(|| baked.to_owned()),
            document_schema_revision: manifest_publish::document_schema_revision(config.lane),
        },
    );
    next.reflected_gold_iceberg_snapshot_id = snapshot.to_owned();
    next.document_count = (current.document_count + documents.new)
        .checked_sub(u64::try_from(documents.deletes.len())?)
        .context("the change set deletes more PNUs than the packs answer for")?;
    next.reflected_gold_snapshot_tag = None;
    answers_for_every_gold_row(config, &next)?;
    Ok(next)
}

/// The packs answer for exactly the rows the catalog records for the snapshot they reflect: a
/// patch or a reflect that drifted from Gold is refused now, not at the next re-bake.
fn answers_for_every_gold_row(
    config: &PublishConfig,
    next: &SectionPacksState,
) -> anyhow::Result<()> {
    let expected = config
        .gold_record_count
        .context("a pack publish holds the packs to the Gold row count the catalog records")?;
    ensure!(
        next.document_count == expected,
        "the packs would answer for {} PNUs, but Gold snapshot {} holds {expected} rows",
        next.document_count,
        config.expected_gold_snapshot
    );
    Ok(())
}
