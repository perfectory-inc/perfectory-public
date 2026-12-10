//! Running one changed release: stage its Bronze and export it; the publisher's `DuckDB` loads it
//! (`duckdb_release`, root ADR-0599).
//!
//! The export is the release's own publisher, started as a child of this command: it runs inside
//! the unit's memory bound (`MemoryMax`), reads the host's database and the legal-dong projection
//! directly, and needs no image of its own.
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{bail, ensure, Context};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{
    lane::{ExportKind, LaneContract},
    release::Release,
};
use crate::silver_handoff_io::{bronze_reader, open_source, InputSource};

/// What the unit and its script hand this command about the release it runs from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct Runtime {
    /// This lane's state directory: the host's data disk, or an AWS run's output directory.
    pub lane_root: PathBuf,
    /// The publisher binary that runs the export.
    pub publisher: PathBuf,
}

impl Runtime {
    pub(in crate::remote_lakehouse_job) fn work(&self) -> PathBuf {
        self.lane_root.join("work")
    }

    /// Empties the lane's work directory: one release at a time, and a failed attempt's staged
    /// ZIPs (gigabytes) never pile up beside the next one.
    pub(in crate::remote_lakehouse_job) fn reset_work(&self) -> anyhow::Result<()> {
        let work = self.work();
        if work.exists() {
            fs::remove_dir_all(&work)
                .with_context(|| format!("cannot empty {}", work.display()))?;
        }
        fs::create_dir_all(&work).with_context(|| format!("cannot create {}", work.display()))?;
        Ok(())
    }
}

/// Where the export writes its handoff, under the lane's work directory.
pub(in crate::remote_lakehouse_job) const HANDOFF: &str = "handoff";
const EXPORT_SUMMARY: &str = "export-summary.json";
/// The environment the lane's export reads, from the release the ledger picked.
pub(in crate::remote_lakehouse_job) fn export_environment(
    contract: &LaneContract,
    release: &Release,
    identity: &str,
    work: &Path,
) -> anyhow::Result<Vec<(String, String)>> {
    let path = |relative: &str| work.join(relative).to_string_lossy().into_owned();
    let mut env = Vec::new();
    let mut set = |prefix: &str, name: &str, value: String| {
        env.push((format!("{prefix}_{name}"), value));
    };
    match contract.kind {
        ExportKind::Title | ExportKind::Unit | ExportKind::UnitArea => {
            let (prefix, primary, handoff) = match contract.kind {
                ExportKind::Title => (
                    "FOUNDATION_PLATFORM_BUILDING_REGISTER_TITLE_SILVER_HANDOFF",
                    "title",
                    format!("{HANDOFF}/rows.jsonl"),
                ),
                ExportKind::Unit => (
                    "FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_SILVER_HANDOFF",
                    "unit",
                    HANDOFF.to_owned(),
                ),
                _ => (
                    "FOUNDATION_PLATFORM_BUILDING_REGISTER_UNIT_AREA_SILVER_HANDOFF",
                    "unit_area",
                    HANDOFF.to_owned(),
                ),
            };
            let object = release.object(primary)?;
            set(prefix, "BRONZE_ROOT", work.to_string_lossy().into_owned());
            set(prefix, "SOURCE_SLUG", object.slug.clone());
            set(prefix, "SOURCE_OBJECT", object.file_name().to_owned());
            set(prefix, "OUTPUT_PATH", path(&handoff));
            set(prefix, "SUMMARY_PATH", path(EXPORT_SUMMARY));
            set(prefix, "SOURCE_SNAPSHOT_ID", identity.to_owned());
            set(prefix, "VALID_FROM_UTC", release.valid_from_utc());
            if let Some(rows) = contract.export_chunk_rows {
                set(prefix, "OUTPUT_FORMAT", "parquet".to_owned());
                set(prefix, "CHUNK_ROWS", rows.to_string());
            }
            if contract.kind == ExportKind::Unit {
                for (role, name) in [("title", "TITLE"), ("basis", "BASIS")] {
                    let parent = release.object(role)?;
                    set(prefix, &format!("{name}_SOURCE_SLUG"), parent.slug.clone());
                    set(
                        prefix,
                        &format!("{name}_SOURCE_OBJECT"),
                        parent.file_name().to_owned(),
                    );
                }
                // Staff-approved unit overrides are part of the derivation (ADR-0125).
                set(prefix, "APPLY_APPROVED_OVERRIDES", "1".to_owned());
            }
        }
        ExportKind::HubParts { env_prefix } => {
            let object = release.object("source")?;
            set(env_prefix, "INPUT_OBJECT_KEY", object.object_key.clone());
            set(
                env_prefix,
                "INPUT_OBJECT_BYTES",
                object.size_bytes.to_string(),
            );
            set(env_prefix, "OUTPUT_PATH", path(HANDOFF));
            set(env_prefix, "SOURCE_SNAPSHOT_ID", identity.to_owned());
            set(env_prefix, "SUMMARY_PATH", path(EXPORT_SUMMARY));
        }
        ExportKind::Land { .. } => {
            anyhow::bail!("a land release exports object by object (land::export_environment)")
        }
    }
    Ok(env)
}

/// What a HUB part export reports in its summary (`hub_register_silver_export`): the parts it
/// wrote in the handoff directory, in order, and the release's row accounting.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct HubExport {
    pub schema_version: u32,
    pub status: String,
    pub input_object_key: String,
    pub source_snapshot_id: String,
    pub vintage: String,
    pub rows_per_part: u64,
    pub rows_read: u64,
    pub rows_emitted: u64,
    pub rejected_rows: u64,
    pub pnu_ok: u64,
    pub pnu_bad: u64,
    pub parts: Vec<HubExportPart>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct HubExportPart {
    /// The part's file name in the handoff directory.
    pub file: String,
    pub rows: u64,
    pub bytes: u64,
}

/// What a HUB export's summary must be before its parts are loaded: this release's object, month
/// and identity, complete, and parts that add up, in order, every part full but the last (root
/// ADR-0092).
pub(in crate::remote_lakehouse_job) fn validate_hub_export(
    export: &HubExport,
    release: &Release,
    identity: &str,
) -> anyhow::Result<()> {
    let object = release.sole_object()?;
    ensure!(
        export.schema_version == 1 && export.status == "complete",
        "the HUB export is not complete"
    );
    ensure!(
        export.input_object_key == object.object_key
            && export.vintage == release.vintage()
            && export.source_snapshot_id == identity,
        "the HUB export summary belongs to another release"
    );
    ensure!(
        export.rows_read == export.rows_emitted + export.rejected_rows
            && export.pnu_ok + export.pnu_bad == export.rows_emitted
            && export.rows_emitted > 0
            && export.rows_per_part > 0
            && export.parts.iter().map(|part| part.rows).sum::<u64>() == export.rows_emitted,
        "the HUB export's row accounting disagrees"
    );
    for (index, part) in export.parts.iter().enumerate() {
        ensure!(
            part.file.starts_with(&format!("part-{:04}.", index + 1))
                && !part.file.contains(['/', '\\'])
                && part.rows > 0
                && part.bytes > 0
                && part.rows <= export.rows_per_part
                && (part.rows == export.rows_per_part || index + 1 == export.parts.len()),
            "the HUB export's parts are out of sequence or empty"
        );
    }
    Ok(())
}

/// The handoff files the export left in the work directory, in load order, and the rows they hold
/// when the export counted them: the titles' `rows.jsonl`; every Parquet part of the units and the
/// unit areas; the parts a HUB export's summary lists, checked against the release.
pub(in crate::remote_lakehouse_job) fn handoffs(
    contract: &LaneContract,
    release: &Release,
    identity: &str,
    work: &Path,
) -> anyhow::Result<(Vec<String>, Option<u64>)> {
    let handoff = work.join(HANDOFF);
    match contract.kind {
        ExportKind::Title => Ok((vec![utf8(handoff.join("rows.jsonl"))?], None)),
        ExportKind::Unit | ExportKind::UnitArea => Ok((parquet_parts(&handoff)?, None)),
        ExportKind::HubParts { .. } => {
            let summary = work.join(EXPORT_SUMMARY);
            let raw = fs::read(&summary)
                .with_context(|| format!("the HUB export left no {}", summary.display()))?;
            let export: HubExport = serde_json::from_slice(&raw)
                .with_context(|| format!("{} is not a HUB export summary", summary.display()))?;
            validate_hub_export(&export, release, identity)?;
            let files = export
                .parts
                .iter()
                .map(|part| utf8(handoff.join(&part.file)))
                .collect::<anyhow::Result<Vec<_>>>()?;
            Ok((files, Some(export.parts.iter().map(|part| part.rows).sum())))
        }
        ExportKind::Land { .. } => bail!("a land release exports object by object (land::load)"),
    }
}

fn utf8(path: PathBuf) -> anyhow::Result<String> {
    path.to_str()
        .map(str::to_owned)
        .with_context(|| format!("{} is not UTF-8", path.display()))
}

/// Every Parquet part in `handoff`, in name order.
fn parquet_parts(handoff: &Path) -> anyhow::Result<Vec<String>> {
    let mut parts = fs::read_dir(handoff)
        .with_context(|| format!("the export left no {}", handoff.display()))?
        .map(|entry| Ok(entry?.path()))
        .filter(|path: &anyhow::Result<PathBuf>| {
            path.as_ref().map_or(true, |path| {
                path.extension().is_some_and(|e| e == "parquet")
            })
        })
        .map(|path| utf8(path?))
        .collect::<anyhow::Result<Vec<_>>>()?;
    ensure!(
        !parts.is_empty(),
        "the export left no Parquet part in {}",
        handoff.display()
    );
    parts.sort();
    Ok(parts)
}

/// Copies the release's ZIPs out of R2 into `work/<object key>`, the layout the local exports
/// read, refusing bytes that differ from the ledger's size or SHA-256.
pub(in crate::remote_lakehouse_job) async fn stage(
    release: &Release,
    work: &Path,
) -> anyhow::Result<()> {
    let storage = bronze_reader().context("staging reads Bronze from R2")?;
    for object in release.objects.values() {
        let destination = work.join(&object.object_key);
        let parent = destination
            .parent()
            .context("a Bronze key has a directory")?
            .to_path_buf();
        fs::create_dir_all(&parent)?;
        let source = open_source(
            &InputSource::R2Object(object.object_key.clone()),
            Some(&storage),
        )
        .await?;
        let expected = (object.size_bytes, object.checksum_sha256.clone());
        let key = object.object_key.clone();
        tokio::task::spawn_blocking(move || {
            copy_verified(source, &parent, &destination, &expected)
        })
        .await
        .context("staging stopped")?
        .with_context(|| format!("cannot stage {key}"))?;
        println!(
            "silver-refresh staged {} bytes={}",
            object.object_key, object.size_bytes
        );
    }
    Ok(())
}

fn copy_verified(
    mut source: impl Read,
    parent: &Path,
    destination: &Path,
    (size, sha256): &(u64, String),
) -> anyhow::Result<()> {
    let mut pending = tempfile::NamedTempFile::new_in(parent)?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 20];
    let mut copied = 0_u64;
    loop {
        let read = source.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        let chunk = buffer.get(..read).context("read past the buffer")?;
        digest.update(chunk);
        pending.write_all(chunk)?;
        copied += u64::try_from(read)?;
    }
    pending.as_file().sync_all()?;
    ensure!(
        copied == *size && format!("{:x}", digest.finalize()) == *sha256,
        "R2 bytes differ from the ledger's size or SHA-256"
    );
    pending.persist(destination)?;
    Ok(())
}

/// Runs the lane's export: the release's publisher, inheriting this unit's environment.
pub(in crate::remote_lakehouse_job) fn export(
    runtime: &Runtime,
    contract: &LaneContract,
    environment: &[(String, String)],
) -> anyhow::Result<()> {
    let status = Command::new(&runtime.publisher)
        .arg(&contract.export)
        .envs(environment.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .with_context(|| format!("cannot start {}", contract.export))?;
    ensure!(status.success(), "{} failed: {status}", contract.export);
    Ok(())
}

/// The branch the batches of load `identity` stage on: one per load, the same on every retry, so a
/// resumed load continues on it (root ADR-0183). The only place a load branch is named.
pub(in crate::remote_lakehouse_job) fn load_branch(identity: &str) -> String {
    format!("load_{}", branch_digest(identity))
}

/// The branch a compare stages load `identity`'s changes on, bucket by bucket, until the lane
/// publishes it as `main` in one fast-forward (root ADR-0318). The only place it is named.
pub(in crate::remote_lakehouse_job) fn changes_branch(identity: &str) -> String {
    format!("changes_{}", branch_digest(identity))
}

fn branch_digest(identity: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = format!("{:x}", Sha256::digest(identity.as_bytes()));
    digest[..16].to_owned()
}

/// Keeps more files of the work directory under the same `evidence/<identity>/` (a land
/// release's export summaries, one per object).
pub(in crate::remote_lakehouse_job) fn keep_files(
    runtime: &Runtime,
    identity: &str,
    names: &[String],
) -> anyhow::Result<()> {
    let evidence = runtime.lane_root.join("evidence").join(identity);
    fs::create_dir_all(&evidence)?;
    for name in names {
        let source = runtime.work().join(name);
        let target = evidence.join(name);
        if source.is_file() && !target.exists() {
            fs::copy(&source, &target)
                .with_context(|| format!("cannot keep {}", source.display()))?;
        }
    }
    Ok(())
}
