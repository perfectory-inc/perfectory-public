//! `export-<lane>-by-pnu-section-packs`: Gold into section packs (root ADR-0147 §1, §4, §5).
//!
//! One run reads one Gold snapshot (sharded by PNU prefix, as the object export is) and writes,
//! per legal dong of the shard and per section asked for, one pack, create-only:
//!
//! - **base** — every row of the shard into generation `PACK_GENERATION` of every section, or of
//!   the sections `PACK_SECTIONS` names (a section re-baked alone, of the reflected snapshot only);
//! - **patch** — with `TARGET_PATCH`, the change set's rows (`PNU_ALLOWLIST_PATH`) as documents and
//!   its deletes (`DELETE_LIST_PATH`) as tombstones, into `g{n}/p{patch}/` of each section, where
//!   `n` is the generation the lane serves that section from (the manifest's `section_packs`), only
//!   for the dongs the change set touches.
//!
//! The documents go through the lane's object export builder (`sections::Renderer`), so a pack
//! holds exactly what an object would have held. Before a dong's packs are written, the gateway's
//! answer for every PNU of the dong is joined from them and compared with that builder's object
//! document (gate 가). A section re-baked alone is joined with the other sections exactly as the
//! lane serves them (their base and patches, read from the bucket), so a re-bake whose ids no
//! longer line up with the served sections is refused before anything of the dong is written.
//! The summary names every pack with its counts; `publish-<lane>-by-pnu-section-packs` checks
//! the listing against it.
//!
//! A shard prefix is at most a legal dong long, so no dong is split across runs. A generation that
//! already holds packs of another Gold snapshot is refused before the first write: create-only
//! makes a re-run of the same snapshot idempotent, and nothing else may mix into a generation.
//! Dongs are written as they pass, so a run that fails on a later dong leaves the passing dongs'
//! packs behind: unpublished, never served, and reused byte for byte by a re-run.

use foundation_shared_kernel::settings;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{ensure, Context};
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use lakehouse_infrastructure::IcebergSnapshotManifestList;
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};
use sha2::{Digest, Sha256};

use super::super::{
    parse_max_concurrency, read_pnu_allowlist, select_rows_by, write_summary, MAX_ROWS_PER_RUN,
};
use super::expansion::{self, ExpansionProbe, Probe};
use super::sections::{self, PackDocument, PackProvenance, Renderer};
use super::takeover::{BasinReader, BasinServed, Explained, Takeover, TakeoverCheck};
use super::{gate, read};
use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::by_pnu_pack::{self, Pack, PackIdentity, PackWriter};
use crate::by_pnu_section_pack_manifest::SectionPacksState;
use crate::by_pnu_serving_manifest::ServedManifest;
use crate::by_pnu_serving_patch_export::{self as patch_export, PatchTarget};
use crate::by_pnu_serving_store::{local_root, ByPnuServingStore};
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::lakehouse_snapshot_scan::{scan_snapshot_rows_kept, KeptPrefix, TableReader};
use crate::r2_layout::by_pnu_packs;

/// The schema of a lane's export summary; the publish reads only its own lane's (a pack-only
/// lane's summary names its own Gold table, which the publish holds it to).
pub const fn summary_schema_version(lane: ByPnuLane) -> &'static str {
    match lane {
        ByPnuLane::Building => "foundation-platform.building_by_pnu_section_pack_export_summary.v1",
        ByPnuLane::Parcel => "foundation-platform.parcel_by_pnu_section_pack_export_summary.v1",
        ByPnuLane::Pack(_) => "foundation-platform.by_pnu_section_pack_export_summary.v1",
    }
}
const DEFAULT_MAX_CONCURRENCY: usize = 16;
/// How many differing PNUs a refusal names.
const MAX_DIFFERING: usize = 20;

#[derive(Clone, Debug)]
pub struct BakeConfig {
    pub lane: ByPnuLane,
    pub output: ProfileStoreConfig,
    /// The generation a base bake writes. A patch names none: each section's patch goes under the
    /// generation the lane serves that section from.
    pub generation: Option<u64>,
    pub sections: Vec<String>,
    pub patch: Option<PatchTarget>,
    pub upserts: Option<BTreeSet<String>>,
    pub pnu_prefix: Option<String>,
    pub expected_gold_snapshot: Option<String>,
    pub max_concurrency: usize,
    pub summary_path: PathBuf,
    /// Sample candidates per million PNUs (`gate::candidate_rate` of the Gold's record count);
    /// `None` is the contract's rate.
    pub sample_candidates_per_million: Option<u64>,
    /// Where each finished dong is recorded, so a run stopped inside a shard resumes at the dong.
    pub progress: Option<DongProgress>,
}

pub use super::dong_records::DongProgress;
use super::dong_records::{read_dong_record, write_dong_record, DongIdentity, DongRecord};

impl BakeConfig {
    fn from_env(lane: ByPnuLane) -> anyhow::Result<Self> {
        let env =
            |name: &str| -> anyhow::Result<Option<String>> { Ok(settings::one(&lane.env(name))?) };
        ensure!(
            env("CONFIRM_PACK_EXPORT")?.is_some_and(|value| value.eq_ignore_ascii_case("true")),
            "{} must be true",
            lane.env("CONFIRM_PACK_EXPORT")
        );
        let generation = env("PACK_GENERATION")?
            .map(|raw| {
                raw.parse::<u64>()
                    .ok()
                    .filter(|generation| *generation >= 1)
                    .with_context(|| {
                        format!("{} must be a positive integer", lane.env("PACK_GENERATION"))
                    })
            })
            .transpose()?;
        let contract = &lane.section_packs()?.sections;
        let sections = match env("PACK_SECTIONS")? {
            None => contract.clone(),
            Some(raw) => raw
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(ToOwned::to_owned)
                .collect(),
        };
        ensure!(
            !sections.is_empty() && sections.iter().all(|name| contract.contains(name)),
            "{} names sections outside the contract's {contract:?}",
            lane.env("PACK_SECTIONS")
        );
        let patch = patch_export::from_env(lane, |name| Ok(settings::one(name)?))?;
        ensure!(
            patch.is_some() != generation.is_some(),
            "a base names its generation as {}; a patch names none, each section's patch goes \
             under the generation the lane serves it from",
            lane.env("PACK_GENERATION")
        );
        let upserts = env("PNU_ALLOWLIST_PATH")?
            .map(|raw| {
                let path = std::path::Path::new(raw.as_str());
                if patch.is_some() {
                    patch_export::read_pnu_list(lane, path)
                } else {
                    read_pnu_allowlist(path)
                }
            })
            .transpose()?;
        ensure!(
            patch.is_none() || (upserts.is_some() && sections == *contract),
            "a patch names its upserts as {} and writes every section",
            lane.env("PNU_ALLOWLIST_PATH")
        );
        let unit_length = crate::by_pnu_gateway_contract::section_pack_policy()?.unit_prefix_length;
        let progress = match (env("PACK_PROGRESS_DIR")?, env("PACK_PROGRESS_BUILD")?) {
            (Some(dir), Some(build)) if !build.trim().is_empty() => Some(DongProgress {
                dir: PathBuf::from(dir),
                build,
            }),
            (None, None) => None,
            _ => anyhow::bail!(
                "{} and {} are set together",
                lane.env("PACK_PROGRESS_DIR"),
                lane.env("PACK_PROGRESS_BUILD")
            ),
        };
        let pnu_prefix = env("PNU_PREFIX")?;
        if let Some(prefix) = &pnu_prefix {
            ensure!(
                (1..=unit_length).contains(&prefix.len())
                    && prefix.bytes().all(|byte| byte.is_ascii_digit()),
                "{} must be 1 to {unit_length} digits: a pack is one whole legal dong",
                lane.env("PNU_PREFIX")
            );
        }
        Ok(Self {
            lane,
            output: ProfileStoreConfig::parse(
                env("OUTPUT_STORAGE_DRIVER")?
                    .unwrap_or_else(|| "local".to_owned())
                    .as_str(),
                local_root(env("OUTPUT_ROOT")?),
            )?,
            generation,
            sections,
            patch,
            upserts,
            pnu_prefix,
            expected_gold_snapshot: env("EXPECTED_GOLD_ICEBERG_SNAPSHOT_ID")?,
            max_concurrency: env("MAX_CONCURRENCY")?
                .map(|raw| parse_max_concurrency(&raw))
                .transpose()?
                .unwrap_or(DEFAULT_MAX_CONCURRENCY),
            summary_path: PathBuf::from(
                env("PACK_SUMMARY_PATH")?
                    .with_context(|| format!("{} is required", lane.env("PACK_SUMMARY_PATH")))?,
            ),
            // Set from the Gold's record count once the scan has read it (`run`).
            sample_candidates_per_million: None,
            progress,
        })
    }
}

/// What one export run wrote; the publish reads a directory of these.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PackExportSummary {
    pub schema_version: String,
    pub document_schema_version: String,
    pub gold_table: String,
    pub gold_iceberg_snapshot_id: String,
    /// The generation of every section, unless `section_generations` names another for it.
    pub generation: u64,
    /// A patch's sections, each under the generation the lane served it from when it was baked.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub section_generations: BTreeMap<String, u64>,
    pub patch: Option<u64>,
    pub sections: Vec<String>,
    pub pnu_prefix: Option<String>,
    /// Every live row of the Gold snapshot, by its manifests' record counts; not only the shard's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gold_record_count: Option<u64>,
    /// What the shard's scan of the Gold read (root ADR-0314 §4); the bake's run summary adds the
    /// shards up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ShardRead>,
    pub exported_row_count: u64,
    pub tombstone_count: u64,
    pub totals: BTreeMap<String, SectionTotals>,
    pub packs: Vec<PackEntry>,
    /// Gate (가) of this run: documents read back from their packs and compared, before writing.
    pub equality: Equality,
    /// The first patch of a version that expands the served one: the unchanged documents it
    /// sampled and found served with the content it renders (root ADR-0320).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expansion_probe: Option<ExpansionProbe>,
    /// The switch of a takeover: every document held to the one the replaced table's packs serve
    /// (root ADR-0564 §6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeover: Option<TakeoverCheck>,
    /// Per section, the dongs this base bake cut into more than one part (root ADR-0163); empty
    /// for a patch, which follows the served generation's parts.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parts: BTreeMap<String, BTreeMap<String, u32>>,
    /// Documents past one request, served as pages (root ADR-0325).
    #[serde(default)]
    pub paged_documents: u64,
    /// Documents no cut into pages fits, each answered by a page that says so (root ADR-0325 §4):
    /// the lane still publishes, and the bake script fails its run afterwards so it alerts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub withheld: Vec<WithheldDocument>,
    pub elapsed_seconds: f64,
}

/// A document the bake withheld, and why (root ADR-0325 §4).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WithheldDocument {
    pub key: String,
    pub reason: String,
}

impl PackExportSummary {
    /// The generation `section` was written under.
    pub fn generation_of(&self, section: &str) -> u64 {
        self.section_generations
            .get(section)
            .copied()
            .unwrap_or(self.generation)
    }
}

/// What one shard's scan of the Gold read: all its data files is a shard that pruned nothing
/// (on 2026-10-28 every shard read all 4 GB of gold.parcel_panel, root ADR-0314).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ShardRead {
    /// Data files of the Gold snapshot, read or skipped.
    pub data_files: u64,
    /// Data files the scan skipped because their bounds exclude the shard's prefix.
    pub skipped_data_files: u64,
    /// Bytes of the data files it read.
    pub bytes_read: u64,
}

/// What a run compared before writing, and the sample candidates it drew (base runs only).
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Equality {
    /// PNUs whose answer was joined and compared with what it must be: every kept row against its
    /// object document, and, when a section was re-baked alone, every other PNU the lane serves
    /// in the run's dongs against "no document".
    pub compared: u64,
    /// Of those, the ones that matched; counted on its own, so `equal == compared` is a finding.
    pub equal: u64,
    /// Whether the run's sections were joined with the sections the lane serves (a section
    /// re-baked alone) rather than only with each other.
    #[serde(default)]
    pub joined_with_served: bool,
    pub sample_candidates: Vec<String>,
}

/// Per section: what the run's packs hold together.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct SectionTotals {
    pub packs: u64,
    pub documents: u64,
    pub tombstones: u64,
    pub bytes: u64,
    pub head_bytes: u64,
    pub largest_pack_bytes: u64,
    pub largest_head_bytes: u64,
}

/// One written pack.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PackEntry {
    pub section: String,
    pub unit: String,
    pub key: String,
    pub sha256: String,
    pub bytes: u64,
    pub head_bytes: u64,
    pub documents: u64,
    pub tombstones: u64,
    /// A patch pack's PNUs (documents and tombstones); empty for a base pack, whose PNUs are
    /// counted, not listed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pnus: Vec<String>,
    pub outcome: String,
}

/// Prints the shards a generation bake of the lane's settled Gold head runs, planned from its
/// manifests (`lakehouse_snapshot_scan::shard_plan`), to `<lane>_PACK_SHARD_PLAN_PATH`: one JSON
/// object with the snapshot it pins,
/// the snapshot's record count, the export's row cap, and each shard's prefix and the most rows
/// the manifests allow it. `by-pnu-pack-bake.sh` starts from it.
///
/// # Errors
/// Returns an error when the catalog or a manifest cannot be read.
pub async fn plan_shards(lane: ByPnuLane) -> anyhow::Result<()> {
    let table = sections::gold_table(lane).table_name.as_str();
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env()
        .await
        .context("failed to configure the Iceberg catalog")?;
    // The head the bake reflects (root ADR-0615 decision 2-7), as `by_pnu_serving_state` reads it.
    let settled = foundation_publisher_core::partition_states::settled_head(&catalog, table)
        .await?
        .with_context(|| format!("{table} has no snapshot to plan"))?;
    let snapshot = catalog
        .load_snapshot_manifest_list(table, lakehouse_infrastructure::PinnedSnapshot::unkept(settled, "the settled head a plan is chosen from; the shards pin it with baking- before they read it, and an expired one is refused, never planned"))
        .await?
        .with_context(|| format!("{table} no longer holds snapshot {settled}"))?;
    let lakehouse = TableReader::for_table(table).await?;
    let max_rows = u64::try_from(MAX_ROWS_PER_RUN)?;
    let (shards, records) = crate::lakehouse_snapshot_scan::plan_snapshot_shards(
        &lakehouse, &snapshot, "pnu", max_rows,
    )
    .await?;
    let plan = serde_json::json!({
        "table": table,
        "gold_iceberg_snapshot_id": snapshot.snapshot_id.to_string(),
        "manifest_record_count": records,
        "max_rows_per_run": max_rows,
        "shards": shards
            .iter()
            .map(|shard| serde_json::json!({"prefix": shard.prefix, "estimated_rows": shard.estimated_rows}))
            .collect::<Vec<_>>(),
    });
    let path = settings::one(&lane.env("PACK_SHARD_PLAN_PATH"))?
        .with_context(|| format!("{} is required", lane.env("PACK_SHARD_PLAN_PATH")))?;
    std::fs::write(
        &path,
        format!(
            "{plan}
"
        ),
    )
    .with_context(|| format!("failed to write the shard plan {path}"))?;
    tracing::info!(
        table,
        shards = shards.len(),
        records,
        lane = lane.unit(),
        "planned the bake's shards from the manifests"
    );
    Ok(())
}

/// Runs the export.
///
/// # Errors
/// Refuses on any failed check; packs already written stay (create-only, same bytes on re-run).
pub async fn run(lane: ByPnuLane, basin: Arc<dyn BasinReader>) -> anyhow::Result<()> {
    sections::check_contract_sections(lane)?;
    let mut config = BakeConfig::from_env(lane)?;
    let table = sections::gold_table(lane).table_name.as_str();
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env()
        .await
        .context("failed to configure the Iceberg catalog")?;
    if let Some(pinned) = &config.expected_gold_snapshot {
        let pins = crate::by_pnu_serving_pins::SnapshotPins::for_output(&config.output).await?;
        crate::by_pnu_serving_pins::pin_bake(&pins, lane, table, pinned).await?;
    }
    let snapshot = crate::by_pnu_serving_pins::load_baked_snapshot(
        &catalog,
        table,
        config.expected_gold_snapshot.as_deref(),
    )
    .await?;
    let lakehouse = TableReader::for_table(table).await?;
    let store = ByPnuServingStore::open(lane, &config.output)?;
    let renderer = Renderer::load(lane).await?;
    // The first patch of a version that expands the served one also reads a sample of the rows
    // it does not change, to hold them to what is served (root ADR-0320).
    let probe = match &config.patch {
        Some(_) => Probe::needed(lane, served_state(lane, &store).await?),
        None => None,
    };
    // Packs baked from another table: this is a takeover's switch (root ADR-0564 §6).
    let mut takeover = Takeover::needed(
        lane,
        table,
        served_state_if_any(lane, &store).await?,
        config.patch.is_some(),
        &store,
    )
    .await?;
    // Across catalogs, its differences are explained by the served Basin table's rows (2026-12-10
    // addendum of §6-5).
    if let Some(takeover) = takeover.as_mut() {
        takeover
            .read_basin(
                BasinServed::from_env(lane)?,
                matches!(lakehouse, TableReader::Vended(_)),
                config.pnu_prefix.as_deref(),
                &|row| renderer.key(row),
                &basin,
            )
            .await?;
    }
    let (rows, gold_record_count, shard_read) =
        scan(&config, &renderer, &lakehouse, &snapshot, probe.as_ref()).await?;
    let provenance = snapshot_provenance(&snapshot);
    // Before anything is written: a refused probe leaves no pack behind.
    let expansion_probe = match &probe {
        Some(probe) => Some(
            expansion::run(
                probe,
                &store,
                &provenance,
                &renderer,
                &rows,
                config.upserts.as_ref(),
                config.max_concurrency,
            )
            .await?,
        ),
        None => None,
    };
    // A small lane draws its candidates at a rate that still yields gate (나)'s sample.
    config.sample_candidates_per_million = Some(gate::candidate_rate(gold_record_count)?);
    let mut summary = bake(
        &config,
        &store,
        &provenance,
        &rows,
        &renderer,
        takeover.as_ref(),
    )
    .await?;
    summary.gold_record_count = Some(gold_record_count);
    summary.expansion_probe = expansion_probe;
    summary.read = Some(shard_read);
    write_summary(&config.summary_path, &summary)?;
    tracing::info!(
        generation = summary.generation,
        patch = summary.patch,
        exported_row_count = summary.exported_row_count,
        tombstone_count = summary.tombstone_count,
        packs = summary.packs.len(),
        elapsed_seconds = summary.elapsed_seconds,
        lane = lane.unit(),
        "section pack export succeeded"
    );
    Ok(())
}

fn snapshot_provenance(snapshot: &IcebergSnapshotManifestList) -> PackProvenance {
    PackProvenance {
        table: snapshot.table_name.clone(),
        iceberg_snapshot_id: snapshot.snapshot_id.to_string(),
        metadata_location: snapshot.metadata_location.clone(),
        manifest_list_location: snapshot.manifest_list_location.clone(),
    }
}

/// The kept rows, the rows the whole snapshot holds (position deletes applied), and what the scan
/// read.
async fn scan(
    config: &BakeConfig,
    renderer: &Renderer,
    lakehouse: &TableReader,
    snapshot: &IcebergSnapshotManifestList,
    probe: Option<&Probe>,
) -> anyhow::Result<(Vec<JsonMap<String, JsonValue>>, u64, ShardRead)> {
    let rows = scan_snapshot_rows_kept(
        sections::gold_table(config.lane),
        lakehouse,
        snapshot,
        |row| scan_keeps(config, renderer, probe, row),
        Some(MAX_ROWS_PER_RUN),
        // Only the data files whose PNU bounds can hold the shard are opened (root ADR-0164).
        config.pnu_prefix.as_deref().map(KeptPrefix::pnu),
    )
    .await?;
    // The scheduled bake splits a shard on these words, as it does for the object export.
    ensure!(
        !rows.keep_limit_exceeded,
        "this shard keeps more than {MAX_ROWS_PER_RUN} rows; shard the run with {}, not a bigger \
         heap",
        config.lane.env("PNU_PREFIX")
    );
    rows.ensure_complete()?;
    let read = ShardRead {
        data_files: rows.data_file_count,
        skipped_data_files: rows.skipped_data_file_count,
        bytes_read: rows.read_file_bytes,
    };
    let gold = sections::gold_table(config.lane);
    // A table of appended row versions holds every version of a kept key: the documents are of its
    // current rows, by the contract's one rule (root ADR-0564 §4), and its rows are the current rows
    // the catalog records for the snapshot. A key whose newest row is a removal marker has none.
    let (kept, live) = if gold.current_row_latest().is_some() {
        let current = gold
            .current_rows(&rows.rows)
            .map_err(|error| anyhow::anyhow!("{error}"))?
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let live =
            gate::gold_record_count(config.lane, &snapshot.snapshot_id.to_string(), None).await?;
        (current, live)
    } else {
        let live = rows.live_record_count();
        (rows.rows, live)
    };
    let kept_keys = kept
        .iter()
        .filter_map(|row| renderer.key(row).ok())
        .collect::<Vec<_>>();
    patch_export::refuse_live_deletes(config.patch.as_ref(), kept_keys.iter().map(String::as_str))?;
    Ok((kept, live, read))
}

/// Whether the scan keeps `row`. The change set and the delete list name the lane's keys (root
/// ADR-0204: a PNU, then the key suffix), so the row is matched by its key, never by its bare PNU.
/// On 2026-10-30 the unit-price lane's first patch matched bare PNUs against `<pnu><building_id>`
/// keys, kept none of its 283 upserts and refused them all as absent from the Gold snapshot.
/// A row without a key is kept, so the selection refuses it by name.
pub(super) fn scan_keeps(
    config: &BakeConfig,
    renderer: &Renderer,
    probe: Option<&Probe>,
    row: &JsonMap<String, JsonValue>,
) -> bool {
    let (Some(pnu), Ok(key)) = (
        row.get("pnu").and_then(JsonValue::as_str),
        renderer.key(row),
    ) else {
        return true;
    };
    patch_export::keeps(
        &key,
        config.pnu_prefix.as_deref(),
        config.upserts.as_ref(),
        config.patch.as_ref(),
    ) || probe.is_some_and(|probe| probe.keeps(pnu))
}

/// Where each baked section goes, and what a section re-baked alone is joined with.
struct Plan {
    generations: BTreeMap<String, u64>,
    served: Option<ServedSections>,
    /// A patch's sections cut their dongs as the served generation does (root ADR-0163); a base
    /// bake decides its own parts and names none here.
    parts: BTreeMap<String, by_pnu_packs::Parts>,
}

/// The sections a run does not bake, as the lane serves them: the view of them and, per section,
/// the dongs its base generation holds a pack for.
struct ServedSections {
    view: read::PackView,
    bases: BTreeMap<String, BTreeSet<String>>,
}

impl Plan {
    fn parts(&self, section: &str) -> by_pnu_packs::Parts {
        self.parts.get(section).cloned().unwrap_or_default()
    }

    fn generation(&self, section: &str) -> anyhow::Result<u64> {
        self.generations
            .get(section)
            .copied()
            .with_context(|| format!("the run does not bake section {section}"))
    }
}

/// The `section_packs` block of the live manifest.
async fn served_state(
    lane: ByPnuLane,
    store: &ByPnuServingStore,
) -> anyhow::Result<Option<SectionPacksState>> {
    let (bytes, _) = store
        .read_manifest()
        .await
        .with_context(|| format!("the {} lane has no readable manifest", lane.unit()))?;
    Ok(ServedManifest::parse(lane, &bytes)
        .context("the live manifest cannot be read")?
        .section_packs)
}

/// [`served_state`], or `None` before the lane's first publish.
async fn served_state_if_any(
    lane: ByPnuLane,
    store: &ByPnuServingStore,
) -> anyhow::Result<Option<SectionPacksState>> {
    if !store
        .exists(crate::r2_layout::by_pnu::manifest_key(lane)?)
        .await?
    {
        return Ok(None);
    }
    served_state(lane, store).await
}

/// Each section's generation: a whole base bake writes `PACK_GENERATION`; a patch writes each
/// section under the generation the lane serves it from; a section re-baked alone writes a new
/// generation of the reflected snapshot and is joined with the served sections beside it.
async fn plan(
    config: &BakeConfig,
    store: &ByPnuServingStore,
    provenance: &PackProvenance,
) -> anyhow::Result<Plan> {
    let contract = &config.lane.section_packs()?.sections;
    if let (None, Some(generation)) = (&config.patch, config.generation) {
        if config.sections == *contract {
            return Ok(Plan {
                generations: config
                    .sections
                    .iter()
                    .map(|name| (name.clone(), generation))
                    .collect(),
                served: None,
                parts: BTreeMap::new(),
            });
        }
    }
    let state = served_state(config.lane, store).await?.with_context(|| {
        if config.patch.is_some() {
            "a pack patch goes over the packs the lane serves, and the manifest names none"
        } else {
            "a section re-baked alone is joined with the sections the lane serves, and the \
             manifest names none; a first bake bakes every section"
        }
    })?;
    let served_generation = |name: &str| -> anyhow::Result<u64> {
        state
            .sections
            .iter()
            .find(|section| section.name == name)
            .map(|section| section.generation)
            .with_context(|| format!("the served packs have no section {name}"))
    };
    if let Some(patch) = &config.patch {
        ensure!(
            patch.patch > state.newest_patch(),
            "patch {} is not above the newest patch {} the packs serve",
            patch.patch,
            state.newest_patch()
        );
        let view = read::PackView::served(store, config.lane, &state).await?;
        return Ok(Plan {
            generations: config
                .sections
                .iter()
                .map(|name| Ok((name.clone(), served_generation(name)?)))
                .collect::<anyhow::Result<_>>()?,
            served: None,
            parts: view
                .sections
                .into_iter()
                .map(|section| (section.name, section.parts))
                .collect(),
        });
    }
    let generation = config
        .generation
        .context("a base bake names its generation")?;
    ensure!(
        provenance.iceberg_snapshot_id == state.reflected_gold_iceberg_snapshot_id,
        "a section re-baked alone must be of the reflected snapshot {}, not {}; a new snapshot \
         re-bakes every section",
        state.reflected_gold_iceberg_snapshot_id,
        provenance.iceberg_snapshot_id
    );
    for name in &config.sections {
        let served = served_generation(name)?;
        ensure!(
            generation > served,
            "section {name} generation may only move forward from {served}, not to {generation}"
        );
    }
    let mut view = read::PackView::served(store, config.lane, &state).await?;
    view.sections
        .retain(|section| !config.sections.contains(&section.name));
    let mut bases = BTreeMap::new();
    for section in &view.sections {
        let units = store
            .list_pack_keys(&section.name, section.generation, None)
            .await?
            .iter()
            .filter_map(|key| {
                by_pnu_packs::parse_pack_key(config.lane, key).map(|parsed| parsed.unit)
            })
            .collect::<BTreeSet<_>>();
        bases.insert(section.name.clone(), units);
    }
    Ok(Plan {
        generations: config
            .sections
            .iter()
            .map(|name| (name.clone(), generation))
            .collect(),
        served: Some(ServedSections { view, bases }),
        parts: BTreeMap::new(),
    })
}

/// One bake's shared inputs.
struct Run<'a> {
    config: &'a BakeConfig,
    store: &'a ByPnuServingStore,
    provenance: &'a PackProvenance,
    renderer: &'a Renderer,
    plan: &'a Plan,
    takeover: Option<&'a Takeover>,
}

/// Builds and writes the packs of the kept rows.
///
/// # Errors
/// Refuses a row the object export would refuse, a generation holding another snapshot's packs,
/// a dong whose joined answers differ from the object documents, and counts that do not add up.
pub async fn bake(
    config: &BakeConfig,
    store: &ByPnuServingStore,
    provenance: &PackProvenance,
    rows: &[JsonMap<String, JsonValue>],
    renderer: &Renderer,
    takeover: Option<&Takeover>,
) -> anyhow::Result<PackExportSummary> {
    let started = Instant::now();
    // By key: a lane keyed narrower than a PNU (root ADR-0204) has several rows per PNU, and its
    // patch's upserts name keys.
    let selected = select_rows_by(
        rows,
        config.upserts.as_ref(),
        config.pnu_prefix.as_deref(),
        |row| renderer.key(row),
    )?;
    // Rows are grouped by dong and turned into documents one dong at a time, inside the write
    // job: a shard's documents are never all in memory beside its rows.
    let mut units: BTreeMap<String, Vec<&JsonMap<String, JsonValue>>> = BTreeMap::new();
    for row in &selected {
        let pnu = row
            .get("pnu")
            .and_then(JsonValue::as_str)
            .context("a Gold row is missing pnu")?;
        units
            .entry(by_pnu_packs::unit_of(pnu)?.to_owned())
            .or_default()
            .push(row);
    }
    let in_shard = |pnu_or_unit: &str| {
        config
            .pnu_prefix
            .as_deref()
            .is_none_or(|prefix| pnu_or_unit.starts_with(prefix))
    };
    let mut tombstones: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(patch) = &config.patch {
        for pnu in patch.deleted.iter().filter(|pnu| in_shard(pnu)) {
            tombstones
                .entry(by_pnu_packs::unit_of(pnu)?.to_owned())
                .or_default()
                .push(pnu.clone());
        }
    }
    let plan = plan(config, store, provenance).await?;
    refuse_a_foreign_generation(config, store, provenance, &plan).await?;

    let mut all_units = units
        .keys()
        .chain(tombstones.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    // A section re-baked alone is checked in every dong of the shard the lane serves, also those
    // where Gold has no row left.
    if let Some(served) = &plan.served {
        for section in &served.view.sections {
            all_units.extend(
                served
                    .bases
                    .get(&section.name)
                    .into_iter()
                    .flatten()
                    .chain(section.patches.iter().flat_map(|(_, units)| units))
                    .filter(|unit| in_shard(unit))
                    .cloned(),
            );
        }
    }
    // The switch of a takeover holds every PNU the replaced table's packs serve, also in a dong
    // the new table holds no row of.
    if let Some(takeover) = takeover {
        all_units.extend(takeover.served_dongs(store, &in_shard).await?);
    }
    let (no_rows, no_deletes) = (Vec::new(), Vec::new());
    let run = Run {
        config,
        store,
        provenance,
        renderer,
        plan: &plan,
        takeover,
    };
    // Futures are built in a loop, not in a `map` closure: a closure over borrowed rows makes
    // the command's future fail the higher-ranked `Send` check of the command table.
    let mut jobs = Vec::with_capacity(all_units.len());
    for unit in &all_units {
        let rows = units.get(unit).unwrap_or(&no_rows);
        let deleted = tombstones.get(unit).unwrap_or(&no_deletes);
        jobs.push(write_or_resume(&run, unit, rows, deleted));
    }
    let written = stream::iter(jobs)
        .buffer_unordered(config.max_concurrency)
        .try_collect::<Vec<_>>()
        .await?;
    let mut packs = Vec::new();
    let mut equality = Equality {
        joined_with_served: plan.served.is_some(),
        ..Equality::default()
    };
    let mut parts: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
    let (mut paged_documents, mut withheld) = (0, Vec::new());
    let (mut takeover_compared, mut takeover_explained) = (0, Explained::default());
    for (unit_packs, check, cut) in written {
        takeover_compared += check.takeover_compared;
        takeover_explained += &check.takeover_explained;
        packs.extend(unit_packs);
        for (section, (dong, count)) in cut {
            parts.entry(section).or_default().insert(dong, count);
        }
        equality.compared += check.compared;
        equality.equal += check.equal;
        equality.sample_candidates.extend(check.candidates);
        paged_documents += check.paged;
        withheld.extend(check.withheld);
    }
    withheld.sort_by(|a: &WithheldDocument, b| a.key.cmp(&b.key));
    for document in &withheld {
        tracing::warn!(
            key = document.key,
            reason = document.reason,
            lane = config.lane.unit(),
            "document withheld: no cut into pages fits one request (root ADR-0325 §4)"
        );
    }
    packs.sort_by(|a, b| (&a.section, &a.unit).cmp(&(&b.section, &b.unit)));
    equality.sample_candidates.sort_unstable();

    let exported = u64::try_from(selected.len())?;
    let deleted = u64::try_from(tombstones.values().map(Vec::len).sum::<usize>())?;
    let mut totals: BTreeMap<String, SectionTotals> = BTreeMap::new();
    for pack in &packs {
        let total = totals.entry(pack.section.clone()).or_default();
        total.packs += 1;
        total.documents += pack.documents;
        total.tombstones += pack.tombstones;
        total.bytes += pack.bytes;
        total.head_bytes += pack.head_bytes;
        total.largest_pack_bytes = total.largest_pack_bytes.max(pack.bytes);
        total.largest_head_bytes = total.largest_head_bytes.max(pack.head_bytes);
    }
    // The completeness gate of the run: every section holds every kept row and every delete,
    // and the indexes add up to them.
    for section in &config.sections {
        let total = totals.get(section).cloned().unwrap_or_default();
        ensure!(
            total.documents == exported && total.tombstones == deleted,
            "section {section} holds {} documents and {} tombstones but the run kept {exported} \
             rows and {deleted} deletes",
            total.documents,
            total.tombstones
        );
    }
    let anchor = &config.lane.section_packs()?.anchor_section;
    let generation = plan
        .generations
        .get(anchor)
        .or_else(|| plan.generations.values().next())
        .copied()
        .context("the run bakes no section")?;
    Ok(PackExportSummary {
        schema_version: summary_schema_version(config.lane).to_owned(),
        document_schema_version: crate::by_pnu_serving_manifest_publish::document_schema_version(
            config.lane,
        )
        .to_owned(),
        gold_table: provenance.table.clone(),
        gold_iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
        generation,
        section_generations: if config.patch.is_some() {
            plan.generations.clone()
        } else {
            BTreeMap::new()
        },
        patch: config.patch.as_ref().map(|patch| patch.patch),
        sections: config.sections.clone(),
        pnu_prefix: config.pnu_prefix.clone(),
        gold_record_count: None,
        read: None,
        exported_row_count: exported,
        tombstone_count: deleted,
        totals,
        packs,
        equality,
        expansion_probe: None,
        takeover: takeover.map(|takeover| takeover.record(takeover_compared, takeover_explained)),
        parts,
        paged_documents,
        withheld,
        elapsed_seconds: started.elapsed().as_secs_f64(),
    })
}

/// Refuses to add packs to a directory that holds packs of another Gold snapshot.
async fn refuse_a_foreign_generation(
    config: &BakeConfig,
    store: &ByPnuServingStore,
    provenance: &PackProvenance,
    plan: &Plan,
) -> anyhow::Result<()> {
    let patch = config.patch.as_ref().map(|patch| patch.patch);
    for section in &config.sections {
        if let Some(key) = store
            .first_pack_key(section, plan.generation(section)?, patch)
            .await?
        {
            let bytes = store.read_bytes(&key).await?;
            let (header, _) = by_pnu_pack::read_head(&bytes)?;
            ensure!(
                header.gold_iceberg_snapshot_id == provenance.iceberg_snapshot_id,
                "{key} holds packs of Gold snapshot {} but this run is of {}; a new snapshot \
                 goes into a new generation or patch",
                header.gold_iceberg_snapshot_id,
                provenance.iceberg_snapshot_id
            );
        }
    }
    Ok(())
}

/// What one dong's packs were checked against before they were written.
#[derive(Debug, Default)]
pub(super) struct UnitCheck {
    pub(super) compared: u64,
    pub(super) equal: u64,
    /// The first PNUs that did not answer as they must.
    pub(super) differing: Vec<String>,
    pub(super) candidates: Vec<String>,
    /// Documents of the dong served as pages, and the ones withheld (root ADR-0325).
    pub(super) paged: u64,
    pub(super) withheld: Vec<WithheldDocument>,
    /// The switch of a takeover: documents held to their served answer, every one equal but those
    /// whose Gold row moved across catalogs (`takeover_explained`).
    pub(super) takeover_compared: u64,
    pub(super) takeover_explained: Explained,
}

impl UnitCheck {
    fn tally(&mut self, pnu: &str, equal: bool) {
        self.compared += 1;
        if equal {
            self.equal += 1;
        } else if self.differing.len() < MAX_DIFFERING {
            self.differing.push(pnu.to_owned());
        }
    }

    /// Refuses a dong any of whose PNUs did not answer as it must.
    ///
    /// # Errors
    /// Names the dong and the first differing PNUs.
    pub(super) fn require_equal(&self, unit: &str) -> anyhow::Result<()> {
        ensure!(
            self.equal == self.compared,
            "legal dong {unit}: {} of {} PNUs answer from the packs as they must; differing: {:?}. \
             Nothing of this dong is written",
            self.equal,
            self.compared,
            self.differing
        );
        Ok(())
    }
}

/// One dong: its documents, every baked section's pack laid out and read back in memory, the
/// gateway's answer joined from them (and from the served sections beside a section re-baked
/// alone) and compared with the object documents (gate 가), then the packs written.
/// One pack laid out for one unit of one dong: the section, the unit (the dong or one of its
/// parts), the bytes, and the documents and deletes it holds.
pub(super) struct LaidOut {
    pub(super) section: String,
    pub(super) unit: String,
    pub(super) bytes: Vec<u8>,
    pub(super) documents: Vec<PackDocument>,
    pub(super) deleted: Vec<String>,
}

/// The dongs a base bake cut into parts, as `(section, (dong, count))`.
pub(super) type Cut = Vec<(String, (String, u32))>;

/// `write_unit`, or the record of the same dong an earlier run of this build finished
/// (`DongProgress`); a dong it writes is recorded once its packs are written.
async fn write_or_resume(
    run: &Run<'_>,
    dong: &str,
    rows: &[&JsonMap<String, JsonValue>],
    deleted: &[String],
) -> anyhow::Result<(Vec<PackEntry>, UnitCheck, Cut)> {
    let Some(progress) = &run.config.progress else {
        return write_unit(run, dong, rows, deleted).await;
    };
    let identity = DongIdentity {
        build: progress.build.clone(),
        document_schema_version: crate::by_pnu_serving_manifest_publish::document_schema_version(
            run.config.lane,
        )
        .to_owned(),
        gold_iceberg_snapshot_id: run.provenance.iceberg_snapshot_id.clone(),
        generations: run.plan.generations.clone(),
        patch: run.config.patch.as_ref().map(|patch| patch.patch),
        sections: run.config.sections.clone(),
        rows: u64::try_from(rows.len())?,
        deleted: u64::try_from(deleted.len())?,
    };
    let path = progress.dir.join(format!("{dong}.json"));
    if let Some(record) = read_dong_record(&path)?.filter(|record| record.identity == identity) {
        let check = UnitCheck {
            compared: record.compared,
            equal: record.equal,
            differing: Vec::new(),
            candidates: record.candidates,
            paged: record.paged,
            withheld: record.withheld,
            takeover_compared: record.takeover_compared,
            takeover_explained: record.takeover_explained,
        };
        let packs = record
            .packs
            .into_iter()
            .map(|pack| PackEntry {
                outcome: "resumed".to_owned(),
                ..pack
            })
            .collect();
        return Ok((packs, check, record.cut));
    }
    let (packs, check, cut) = write_unit(run, dong, rows, deleted).await?;
    let record = DongRecord {
        identity,
        packs: packs.clone(),
        compared: check.compared,
        equal: check.equal,
        candidates: check.candidates.clone(),
        paged: check.paged,
        withheld: check.withheld.clone(),
        cut: cut.clone(),
        takeover_compared: check.takeover_compared,
        takeover_explained: check.takeover_explained.clone(),
    };
    write_dong_record(progress, &path, &record)?;
    Ok((packs, check, cut))
}

async fn write_unit(
    run: &Run<'_>,
    dong: &str,
    rows: &[&JsonMap<String, JsonValue>],
    deleted: &[String],
) -> anyhow::Result<(Vec<PackEntry>, UnitCheck, Cut)> {
    let documents = rows
        .iter()
        .map(|row| run.renderer.render(run.provenance, row))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let patch = run.config.patch.as_ref().map(|patch| patch.patch);
    let mut laid_out = Vec::with_capacity(run.config.sections.len());
    let mut cut = Vec::new();
    if !documents.is_empty() || !deleted.is_empty() {
        for section in &run.config.sections {
            let parts = lay_out_parts(run, section, dong, &documents, deleted)?;
            if patch.is_none() {
                if let Some(first) = parts.first() {
                    let count = u32::try_from(parts.len())?;
                    if first.unit != dong {
                        cut.push((section.clone(), (dong.to_owned(), count)));
                    }
                }
            }
            laid_out.extend(parts);
        }
    }
    let served = match &run.plan.served {
        Some(served) => {
            read::load_unit(run.store, &served.view, dong, &|section, unit| {
                served
                    .bases
                    .get(section)
                    .is_some_and(|units| units.contains(unit))
            })
            .await?
            .sections
        }
        None => Vec::new(),
    };
    let mut check = check_round_trip(
        run.config.lane,
        &laid_out,
        &served,
        &documents,
        deleted,
        patch,
        run.config.sample_candidates_per_million,
    )?;
    check.require_equal(dong)?;
    if let Some(takeover) = run.takeover {
        (check.takeover_compared, check.takeover_explained) = takeover
            .check_dong(run.store, dong, &documents, rows)
            .await?;
    }
    for document in &documents {
        check.paged += u64::from(!document.more_pages.is_empty());
        if let Some(reason) = &document.withheld {
            check.withheld.push(WithheldDocument {
                key: document.pnu.clone(),
                reason: reason.clone(),
            });
        }
    }
    let mut packs = Vec::with_capacity(laid_out.len());
    for pack in laid_out {
        packs.push(write_pack(run, pack).await?);
    }
    Ok((packs, check, cut))
}

/// One section of one dong, laid out as the packs it is written as. A base bake lays every dong
/// out as one pack whatever its size (root ADR-0233: the gateway reads every pack by head and
/// range, so a large dong costs a request no more than a small one; the pack writer holds its
/// head and documents to the request CPU budget). A patch follows the parts the served
/// generation cut the dong into (root ADR-0163), until no served generation has parts: a part
/// with nothing in it is not written, and no part may outgrow what such a generation was held to.
fn lay_out_parts(
    run: &Run<'_>,
    section: &str,
    dong: &str,
    documents: &[PackDocument],
    deleted: &[String],
) -> anyhow::Result<Vec<LaidOut>> {
    let policy = crate::by_pnu_gateway_contract::section_pack_policy()?;
    let generation = run.plan.generation(section)?;
    let lay_out = |unit: &str, documents: &[PackDocument], deleted: &[String]| {
        lay_out_pack(
            run.config,
            generation,
            run.provenance,
            section,
            unit,
            documents,
            deleted,
        )
    };
    let count = if run.config.patch.is_some() {
        run.plan.parts(section).count(dong)
    } else {
        1
    };
    let mut laid_out = Vec::new();
    for part in 0..count {
        let unit = by_pnu_packs::part_unit(dong, part, count)?;
        let mine = |pnu: &str| count <= 1 || by_pnu_packs::fnv1a32(pnu) % count == part;
        let documents = documents
            .iter()
            .filter(|document| mine(&document.pnu))
            .cloned()
            .collect::<Vec<_>>();
        let deleted = deleted
            .iter()
            .filter(|pnu| mine(pnu))
            .cloned()
            .collect::<Vec<_>>();
        if documents.is_empty() && deleted.is_empty() {
            continue;
        }
        let bytes = lay_out(&unit, &documents, &deleted)?;
        ensure!(
            count <= 1 || u64::try_from(bytes.len())? <= policy.read_path.whole_pack_max_bytes,
            "{section} part {unit} is {} bytes, above the {} the gateway reads whole; raise the \
             part count with a new generation rather than serve it by head and range",
            bytes.len(),
            policy.read_path.whole_pack_max_bytes
        );
        laid_out.push(LaidOut {
            section: section.to_owned(),
            unit,
            bytes,
            documents,
            deleted,
        });
    }
    Ok(laid_out)
}

pub(super) fn lay_out_pack(
    config: &BakeConfig,
    generation: u64,
    provenance: &PackProvenance,
    section: &str,
    unit: &str,
    documents: &[PackDocument],
    deleted: &[String],
) -> anyhow::Result<Vec<u8>> {
    let mut writer = PackWriter::new(PackIdentity {
        lane: config.lane.unit().to_owned(),
        section: section.to_owned(),
        generation,
        patch: config.patch.as_ref().map(|patch| patch.patch),
        unit: unit.to_owned(),
        gold_table: provenance.table.clone(),
        gold_iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
    })?;
    for (pnu, document) in entries(documents, deleted) {
        match document {
            Some(document) if document.more_pages.is_empty() => {
                writer.push_document(pnu, &sections::fragment(document, section)?)?;
            }
            // A document past one request goes in as its pages (root ADR-0325).
            Some(document) => {
                let mut pages = vec![sections::fragment(document, section)?];
                pages.extend(document.more_pages.iter().cloned());
                writer.push_pages(pnu, &pages)?;
            }
            None => writer.push_tombstone(pnu)?,
        }
    }
    writer.finish()
}

fn entries<'a>(
    documents: &'a [PackDocument],
    deleted: &'a [String],
) -> Vec<(&'a str, Option<&'a PackDocument>)> {
    let mut entries: Vec<(&str, Option<&PackDocument>)> = documents
        .iter()
        .map(|document| (document.pnu.as_str(), Some(document)))
        .chain(deleted.iter().map(|pnu| (pnu.as_str(), None)))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    entries
}

/// Gate (가) on one dong, before anything is written.
///
/// - Every baked section's pack, read back from its bytes, holds exactly the fragment the
///   document cuts; anything else is a format defect and stops the run.
/// - The gateway's answer for every document, joined from the baked packs and the `served`
///   sections beside them (a section re-baked alone), is compared byte for byte with the object
///   document the same row renders; every other PNU the served sections answer must not answer
///   as a document. Both are tallied in [`UnitCheck`], so `equal` is counted, not assumed.
/// - Every delete answers as a tombstone.
pub(super) fn check_round_trip(
    lane: ByPnuLane,
    laid_out: &[LaidOut],
    served: &[read::SectionPacksOfUnit],
    documents: &[PackDocument],
    deleted: &[String],
    patch: Option<u64>,
    candidates_per_million: Option<u64>,
) -> anyhow::Result<UnitCheck> {
    let candidates_per_million = match candidates_per_million {
        Some(rate) => rate,
        None => {
            crate::by_pnu_gateway_contract::section_pack_policy()?
                .cutover_gate
                .sample_candidates_per_million
        }
    };
    let mut baked: Vec<read::SectionPacksOfUnit> = Vec::new();
    for laid in laid_out {
        let section = &laid.section;
        let pack = Pack::read(&laid.bytes)?;
        for document in &laid.documents {
            let entry = pack.find(&document.pnu).with_context(|| {
                format!("the {section} pack {} lost {}", laid.unit, document.pnu)
            })?;
            ensure!(
                pack.document(entry)?.as_deref()
                    == Some(sections::fragment(document, section)?.as_slice()),
                "the {section} pack {} does not read back the fragment of {}",
                laid.unit,
                document.pnu
            );
            // Every page of a paged document reads back, and no other (root ADR-0325).
            ensure!(
                pack.page_count(entry) == 1 + document.more_pages.len(),
                "the {section} pack {} holds {} pages of {}, not {}",
                laid.unit,
                pack.page_count(entry),
                document.pnu,
                1 + document.more_pages.len()
            );
            for (page, bytes) in (2..).zip(&document.more_pages) {
                ensure!(
                    pack.page(entry, page)?.as_ref() == Some(bytes),
                    "the {section} pack {} does not read back page {page} of {}",
                    laid.unit,
                    document.pnu
                );
            }
        }
        ensure!(
            pack.entries.len() == laid.documents.len() + laid.deleted.len(),
            "the {section} pack {} holds {} entries for {} documents and {} deletes",
            laid.unit,
            pack.entries.len(),
            laid.documents.len(),
            laid.deleted.len()
        );
        let entry = match baked.iter_mut().find(|known| &known.name == section) {
            Some(entry) => entry,
            None => {
                baked.push(read::SectionPacksOfUnit {
                    name: section.clone(),
                    patches: Vec::new(),
                    bases: Vec::new(),
                });
                baked.last_mut().context("a section was just pushed")?
            }
        };
        match patch {
            Some(number) => entry.patches.push((number, pack)),
            None => entry.bases.push(pack),
        }
    }
    // Every document and delete is in exactly one unit of each baked section.
    for section in &baked {
        let held = section
            .patches
            .iter()
            .map(|(_, pack)| pack)
            .chain(section.bases.iter())
            .map(|pack| pack.entries.len())
            .sum::<usize>();
        ensure!(
            held == documents.len() + deleted.len(),
            "the {} packs of this dong hold {held} entries for {} documents and {} deletes",
            section.name,
            documents.len(),
            deleted.len()
        );
    }
    // Contract order; a section neither baked here nor served beside them has no pack in this
    // dong, and a document then cannot answer.
    let mut joined = Vec::new();
    for name in &lane.section_packs()?.sections {
        joined.push(
            baked
                .iter()
                .chain(served)
                .find(|section| &section.name == name)
                .cloned()
                .unwrap_or_else(|| read::SectionPacksOfUnit {
                    name: name.clone(),
                    patches: Vec::new(),
                    bases: Vec::new(),
                }),
        );
    }
    let packs = read::UnitPacks {
        lane,
        sections: joined,
    };
    let mut check = UnitCheck::default();
    for document in documents {
        let answer = match read::resolve(&packs, &document.pnu) {
            // The bake reads back what it just wrote, under this release's schema.
            Ok(read::Resolved::Document(fragments)) => read::joined_bytes(
                lane,
                &[crate::by_pnu_serving_manifest_publish::document_schema_version(lane)],
                &fragments,
            )
            .ok(),
            _ => None,
        };
        check.tally(
            &document.pnu,
            answer.as_deref() == Some(document.bytes.as_slice()),
        );
        if patch.is_none() && gate::is_sample_candidate_at(&document.pnu, candidates_per_million)? {
            check.candidates.push(document.pnu.clone());
        }
    }
    let rendered = documents
        .iter()
        .map(|document| document.pnu.as_str())
        .chain(deleted.iter().map(String::as_str))
        .collect::<BTreeSet<_>>();
    let mut beside = BTreeSet::new();
    for section in served {
        for pack in section
            .patches
            .iter()
            .map(|(_, pack)| pack)
            .chain(section.bases.iter())
        {
            beside.extend(
                pack.entries
                    .iter()
                    .map(|entry| entry.pnu.as_str())
                    .filter(|pnu| !rendered.contains(pnu)),
            );
        }
    }
    for pnu in beside {
        let answers = !matches!(
            read::resolve(&packs, pnu),
            Ok(read::Resolved::Tombstone | read::Resolved::Absent)
        );
        if answers {
            check.tally(pnu, false);
        }
    }
    for pnu in deleted {
        ensure!(
            matches!(read::resolve(&packs, pnu)?, read::Resolved::Tombstone),
            "the packs do not answer {pnu} as deleted"
        );
    }
    Ok(check)
}

async fn write_pack(run: &Run<'_>, laid: LaidOut) -> anyhow::Result<PackEntry> {
    let LaidOut {
        section,
        unit,
        bytes,
        documents,
        deleted,
    } = laid;
    let (unit, documents, deleted) = (unit.as_str(), documents.as_slice(), deleted.as_slice());
    let patch = run.config.patch.as_ref().map(|patch| patch.patch);
    let generation = run.plan.generation(&section)?;
    let pnus = if patch.is_some() {
        entries(documents, deleted)
            .iter()
            .map(|(pnu, _)| (*pnu).to_owned())
            .collect()
    } else {
        Vec::new()
    };
    let head = by_pnu_pack::read_prefix(&bytes)?.head_length();
    let key = by_pnu_packs::pack_key(run.config.lane, &section, generation, patch, unit)?;
    let sha256 = format!("{:x}", Sha256::digest(&bytes));
    let created = run
        .store
        .write_pack_create_only(&key, &bytes, &sha256)
        .await?;
    Ok(PackEntry {
        section,
        unit: unit.to_owned(),
        key,
        sha256,
        bytes: u64::try_from(bytes.len())?,
        head_bytes: u64::try_from(head)?,
        documents: u64::try_from(documents.len())?,
        tombstones: u64::try_from(deleted.len())?,
        pnus,
        outcome: if created { "created" } else { "reused" }.to_owned(),
    })
}
