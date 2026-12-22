//! `verify-<lane>-by-pnu-section-pack-equality`: gate (가) of the cut-over.
//!
//! The comparison itself happens in the bake, before any write: every document is read back from
//! the pack bytes it went into, joined the way the gateway joins it, and compared byte for byte with
//! the object document the same Gold row renders (`bake.rs`). A difference stops the bake. This
//! command adds the bake summaries of one generation up: one Gold snapshot, every contract section,
//! a base and no patch, and exactly the Gold row count compared. It reads files and the catalog's
//! table metadata, and, for a lane other than the parcel lane, the parcel lane's `places` entry of
//! each sampled PNU.
//!
//! It also draws the live check's sample: the PNUs the bakes recorded as candidates (a seeded hash,
//! `gate::is_sample_candidate`), the contract's `latency_sample_size` of them with the lowest rank,
//! less those the Worker does not answer under their PNU (`answered_by_key`). The probe
//! (`latency.rs`), the canary and the monitor read exactly those, and the publish holds both files
//! to the same sample digest.
//!
//! The Gold row count every document is held to is the catalog's record of the summaries'
//! snapshot (`gate::gold_record_count`); `PACK_EXPECTED_DOCUMENT_COUNT`, when an operator states
//! it, must agree with it.
//!
//! When it passes, it writes each section generation's parts index to the
//! output store, create-only: gate (나)'s preview reads the generation as it will be served, so
//! the index must exist before the probe, and this is the first step that sees every shard. The
//! publish writes the same bytes again, which reuses them.

use std::path::{Path, PathBuf};

use anyhow::{ensure, Context};
use futures_util::{stream, StreamExt as _};

use super::bake::{summary_schema_version, PackExportSummary};
use super::gate::{self, EqualityEvidence};
use super::publish;
use crate::by_pnu_gateway_contract::{section_pack_policy, ByPnuLane};
use crate::by_pnu_serving_store::{local_root, ByPnuServingStore};
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::r2_layout::by_pnu_packs;
use foundation_shared_kernel::settings;

#[derive(Clone, Debug)]
pub struct EqualityConfig {
    pub lane: ByPnuLane,
    pub summary_dir: PathBuf,
    pub generation: u64,
    /// The Gold snapshot's row count, from the catalog.
    pub expected_documents: u64,
    pub evidence_path: PathBuf,
}

impl EqualityConfig {
    async fn from_env(lane: ByPnuLane) -> anyhow::Result<Self> {
        let required = |name: &str| -> anyhow::Result<String> {
            settings::one(&lane.env(name))?
                .with_context(|| format!("{} is required", lane.env(name)))
        };
        let summary_dir = PathBuf::from(required("PACK_SUMMARY_DIR")?);
        let stated = settings::one(&lane.env("PACK_EXPECTED_DOCUMENT_COUNT"))?
            .map(|raw| raw.parse::<u64>())
            .transpose()
            .context("the expected document count must be a number")?;
        let first = summary_paths(&summary_dir)?
            .first()
            .map(|path| read_summary(path))
            .transpose()?
            .with_context(|| format!("{} holds no pack export summary", summary_dir.display()))?;
        Ok(Self {
            lane,
            expected_documents: gate::gold_record_count(
                lane,
                &first.gold_iceberg_snapshot_id,
                stated,
            )
            .await?,
            summary_dir,
            generation: required("PACK_GENERATION")?
                .parse()
                .context("the pack generation must be a number")?,
            evidence_path: PathBuf::from(required("PACK_EQUALITY_EVIDENCE_PATH")?),
        })
    }
}

/// The sampled keys the Worker answers under their own PNU, with their units.
///
/// The sample gate (나), the canary and the monitor read. A request names a PNU, and the Worker of a
/// lane other than the parcel lane finds its place through the parcel lane's served `places` index:
/// a key whose PNU the index does not name, or names under another place, is answered otherwise
/// (not found, or the place's document of another code), so it is left out of the sample. The
/// parcel lane's own keys are its index's, baked from the same rows into the probed generation.
///
/// # Errors
/// Refuses when the parcel lane's index cannot be read, and a sample none of whose keys it names.
async fn answered_by_key(
    lane: ByPnuLane,
    keys: Vec<String>,
    units: Vec<String>,
    concurrency: usize,
) -> anyhow::Result<(Vec<String>, Vec<String>)> {
    if matches!(lane, ByPnuLane::Parcel) {
        return Ok((keys, units));
    }
    let store = crate::by_pnu_serving_store::ByPnuServingStore::open(
        ByPnuLane::Parcel,
        &lane_output(lane)?,
    )?;
    let (bytes, _) = store.read_manifest().await?;
    let state = crate::by_pnu_serving_manifest::ServedManifest::parse(ByPnuLane::Parcel, &bytes)?
        .section_packs
        .context("the parcel lane serves no section packs: no PNU finds its place")?;
    let view = super::read::PackView::served(&store, ByPnuLane::Parcel, &state).await?;
    let (store, view) = (&store, &view);
    let placed = stream::iter(keys.iter().cloned())
        .map(|key| async move {
            let place = super::read::place_of(store, view, by_pnu_packs::pnu_of(&key)).await?;
            anyhow::Ok(place.as_deref() == Some(by_pnu_packs::anchor_of(&key)))
        })
        .buffered(concurrency.max(1))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<anyhow::Result<Vec<_>>>()?;
    let mut kept = (Vec::new(), Vec::new());
    for (index, key) in keys.into_iter().enumerate() {
        if placed[index] {
            if let Some(unit) = units.get(index) {
                kept.1.push(unit.clone());
            }
            kept.0.push(key);
        }
    }
    ensure!(
        !kept.0.is_empty(),
        "the parcel lane's places index names no PNU of the {} sample under its place",
        lane.unit()
    );
    tracing::info!(
        sampled = placed.len(),
        answered_by_key = kept.0.len(),
        lane = lane.unit(),
        "the sample keeps the keys the Worker answers under their PNU"
    );
    Ok(kept)
}

/// The store configuration the lane's runs name.
fn lane_output(
    lane: ByPnuLane,
) -> anyhow::Result<crate::industrial_complex_gold_profile_store::ProfileStoreConfig> {
    let env =
        |name: &str| -> anyhow::Result<Option<String>> { Ok(settings::one(&lane.env(name))?) };
    crate::industrial_complex_gold_profile_store::ProfileStoreConfig::parse(
        env("OUTPUT_STORAGE_DRIVER")?
            .unwrap_or_else(|| "local".to_owned())
            .as_str(),
        crate::by_pnu_serving_store::local_root(env("OUTPUT_ROOT")?),
    )
}

/// Every `*.json` file of `dir`, sorted.
pub fn summary_paths(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut paths = std::fs::read_dir(dir)
        .with_context(|| format!("failed to read {}", dir.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    paths.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
    paths.sort();
    Ok(paths)
}

fn read_summary(path: &Path) -> anyhow::Result<PackExportSummary> {
    serde_json::from_slice(&std::fs::read(path)?)
        .with_context(|| format!("{} is not a pack export summary", path.display()))
}

/// Adds the bake summaries up and writes the evidence; fails when it does not pass.
///
/// # Errors
/// Returns an error when a summary cannot be read or the evidence does not pass.
pub async fn run(lane: ByPnuLane) -> anyhow::Result<()> {
    super::sections::check_contract_sections(lane)?;
    let config = EqualityConfig::from_env(lane).await?;
    let mut evidence = verify(&config)?;
    let concurrency = section_pack_policy()?.cutover_gate.probe_concurrency;
    (evidence.sample, evidence.sample_units) = answered_by_key(
        lane,
        std::mem::take(&mut evidence.sample),
        std::mem::take(&mut evidence.sample_units),
        concurrency,
    )
    .await?;
    evidence.sample_sha256 = gate::sample_digest(&evidence.sample);
    evidence.passed = evidence.verdict();
    write_evidence(&config.evidence_path, &evidence)?;
    tracing::info!(
        compared = evidence.compared,
        expected = evidence.expected_documents,
        sample = evidence.sample.len(),
        passed = evidence.passed,
        lane = lane.unit(),
        "section pack equality checked"
    );
    ensure!(
        evidence.passed,
        "the bakes did not compare every Gold row of generation {}; see {}",
        config.generation,
        config.evidence_path.display()
    );
    let env =
        |name: &str| -> anyhow::Result<Option<String>> { Ok(settings::one(&lane.env(name))?) };
    let output = ProfileStoreConfig::parse(
        env("OUTPUT_STORAGE_DRIVER")?
            .unwrap_or_else(|| "local".to_owned())
            .as_str(),
        local_root(env("OUTPUT_ROOT")?),
    )?;
    let store = ByPnuServingStore::open(lane, &output)?;
    let summaries = summary_paths(&config.summary_dir)?
        .iter()
        .map(|path| read_summary(path))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let by_section = publish::packs_by_section(lane, &summaries)?;
    let named = publish::write_parts_indexes(lane, &store, &summaries, &by_section).await?;
    tracing::info!(
        lane = lane.unit(),
        indexes = named.len(),
        "parts indexes written for the preview and the publish"
    );
    Ok(())
}

pub fn write_evidence(path: &Path, evidence: &impl serde::Serialize) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut body = serde_json::to_vec_pretty(evidence)?;
    body.push(b'\n');
    std::fs::write(path, body).with_context(|| format!("failed to write {}", path.display()))
}

/// The evidence of one generation's bake summaries; does not write it.
///
/// # Errors
/// The first `size` of `candidates` in rank order, each once: the gate's sample of a generation.
///
/// # Errors
/// Refuses a key that is not a PNU's.
pub(super) fn ranked_sample(candidates: Vec<String>, size: usize) -> anyhow::Result<Vec<String>> {
    let mut ranked = candidates
        .into_iter()
        .map(|pnu| Ok((gate::sample_rank(&pnu)?, pnu)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    ranked.sort_unstable();
    ranked.dedup();
    Ok(ranked.into_iter().take(size).map(|(_, pnu)| pnu).collect())
}

/// Refuses summaries of another kind, generation, snapshot or section list, and a patch.
pub fn verify(config: &EqualityConfig) -> anyhow::Result<EqualityEvidence> {
    let paths = summary_paths(&config.summary_dir)?;
    let sections = config.lane.section_packs()?.sections.clone();
    let mut snapshot: Option<String> = None;
    let (mut compared, mut equal) = (0_u64, 0_u64);
    let mut candidates = Vec::new();
    let mut anchor_parts = std::collections::BTreeMap::new();
    for path in &paths {
        let summary = read_summary(path)?;
        ensure!(
            summary.schema_version == summary_schema_version(config.lane)
                && summary.generation == config.generation
                && summary.section_generations.is_empty()
                && summary.patch.is_none()
                && summary.sections == sections,
            "{} is not a base bake of generation {} over every contract section",
            path.display(),
            config.generation
        );
        ensure!(
            snapshot
                .get_or_insert_with(|| summary.gold_iceberg_snapshot_id.clone())
                .as_str()
                == summary.gold_iceberg_snapshot_id,
            "the summaries are of more than one Gold snapshot"
        );
        ensure!(
            summary
                .gold_record_count
                .is_none_or(|count| count == config.expected_documents),
            "{} scanned a Gold snapshot of {:?} rows by its manifests, but the catalog records {}",
            path.display(),
            summary.gold_record_count,
            config.expected_documents
        );
        ensure!(
            summary.equality.compared == summary.exported_row_count,
            "{} compared {} of its {} rows",
            path.display(),
            summary.equality.compared,
            summary.exported_row_count
        );
        compared += summary.equality.compared;
        equal += summary.equality.equal;
        candidates.extend(summary.equality.sample_candidates);
        for (dong, count) in summary
            .parts
            .get(&config.lane.section_packs()?.anchor_section)
            .into_iter()
            .flatten()
        {
            anchor_parts.insert(dong.clone(), *count);
        }
    }
    let anchor_parts = crate::r2_layout::by_pnu_packs::Parts::new(anchor_parts)?;
    let snapshot = snapshot.with_context(|| {
        format!(
            "{} holds no pack export summary",
            config.summary_dir.display()
        )
    })?;
    let gate_policy = &section_pack_policy()?.cutover_gate;
    let sample = ranked_sample(candidates, gate_policy.latency_sample_size)?;
    let mut evidence = EqualityEvidence {
        schema_version: gate_policy.evidence_schema_version.clone(),
        kind: gate::EQUALITY_KIND.to_owned(),
        lane: config.lane.unit().to_owned(),
        pack_generation: config.generation,
        gold_iceberg_snapshot_id: snapshot,
        sections,
        shards: u64::try_from(paths.len())?,
        expected_documents: config.expected_documents,
        compared,
        equal,
        sample_seed: gate_policy.sample_seed.clone(),
        sample_sha256: gate::sample_digest(&sample),
        sample_units: sample
            .iter()
            .map(|pnu| anchor_parts.unit_of(pnu))
            .collect::<anyhow::Result<_>>()?,
        sample,
        passed: false,
        written_at_utc: crate::by_pnu_serving_manifest_publish::now(),
    };
    evidence.passed = evidence.verdict();
    Ok(evidence)
}
