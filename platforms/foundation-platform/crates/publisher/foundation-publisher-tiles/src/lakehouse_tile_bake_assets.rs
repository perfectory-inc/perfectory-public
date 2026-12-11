//! The tile bake as the four assets of root ADR-0618 §2, the bake's shared part on AWS: what each
//! asset's step runs inside the tiles task. A caller (the publisher's tile asset commands) reads the
//! served rows of one prefix (§10) into a handoff and its summary, then calls these in turn.
//!
//! - [`bake_partition`]: one prefix's archive, cached on R2 under the hash of its served rows and the
//!   bake recipe (§3): a prefix whose rows and recipe did not move is not baked again. Its own maxzoom
//!   id gate runs beside it; the ids it served and the ids it allowed to be missing (sub-pixel,
//!   ADR-0262) are kept with the archive for the merge.
//! - [`merge_partitions`]: the prefixes' archives merged into one, named after the partitions it
//!   holds, then every gate of a release over it: the byte budget, the maxzoom id gate over the union
//!   of the prefixes' ids, and the first-release equivalence when the active release came from
//!   another oven; first, that every prefix of the served head is baked at the head's input version
//!   (§2 "한 스냅숏"). Its evidence is written to R2 beside it, one per head, whether it passed or
//!   not: a refusal is the merge's outcome, not a failed run. The same archives are merged once.
//! - [`release`]: reads that evidence, refuses what did not pass, and publishes the merged archive
//!   through the one path every bake publishes by ([`super::publish`]): the build, its result, the
//!   promotion and the fold of the edits it carries.

use std::collections::BTreeMap;
use std::io::{BufWriter, Write as _};

use foundation_outbox::object_storage::{ObjectStorageStreamingService as _, R2ObjectStorage};
use foundation_publisher_core::ledger_pool;
use serde::{Deserialize, Serialize};

use super::upload::{gate_built, upload_gated, Archive, Classify, Facts, Upload};
use super::*;

/// The R2 root of a unit's cached prefix archives and merged archives (root ADR-0618 §3). Never
/// served: the Worker reads only release keys.
const CACHE_ROOT: &str = "tiles";
/// The bytes one ranged read of a cached object fetches.
const DOWNLOAD_CHUNK_BYTES: usize = 8 << 20;

/// One prefix's cached archive, as its asset reports it and the merge reads it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Partition {
    /// The feature-id prefix (a 시도, or `all` for a unit baked whole).
    pub prefix: String,
    /// The archive's R2 key; its side files share the stem.
    pub key: String,
    /// The served rows the archive holds.
    pub rows: usize,
    /// Whether this run baked it (`false`: the cache held it).
    pub baked: bool,
    /// The served snapshot the prefix's rows were read from: its summary (the edits it folds, its
    /// parts) is kept beside the archive under it ([`summary_key`]), and the merge and the release
    /// make the unit's summary of the prefixes' ones.
    pub snapshot: String,
    /// The prefix's input version at that snapshot (root ADR-0618 §2): the merge takes the archive
    /// for the head's rows only while the head's version of the prefix is still this one.
    pub input_version: String,
}

/// The served table's head as a merge reads it: its snapshot and each prefix's input version.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Head {
    pub snapshot: String,
    pub versions: BTreeMap<String, String>,
}

/// Why the head's rows are not the partitions' (root ADR-0618 §2 "한 스냅숏"): a prefix the head
/// holds and no partition bakes, one baked at another version, or one the head no longer holds.
fn behind(head: &Head, partitions: &[Partition]) -> Option<String> {
    let baked: BTreeMap<&str, &str> = partitions
        .iter()
        .map(|partition| (partition.prefix.as_str(), partition.input_version.as_str()))
        .collect();
    let mut found = Vec::new();
    for (prefix, version) in &head.versions {
        match baked.get(prefix.as_str()) {
            None => found.push(format!("{prefix}: not baked")),
            Some(baked) if baked != version => {
                found.push(format!(
                    "{prefix}: baked at {baked}, the head is at {version}"
                ));
            }
            Some(_) => {}
        }
    }
    found.extend(
        baked
            .keys()
            .filter(|prefix| !head.versions.contains_key(**prefix))
            .map(|prefix| format!("{prefix}: the head holds no row of it")),
    );
    (!found.is_empty()).then(|| found.join("; "))
}

/// Where the served summary of `partition`'s rows at its snapshot is kept: beside the archive, one
/// per snapshot, as the same rows (one archive) may be served by many.
fn summary_key(partition: &Partition) -> anyhow::Result<String> {
    ensure!(
        !partition.snapshot.is_empty()
            && partition
                .snapshot
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "{:?} is not a snapshot id",
        partition.snapshot
    );
    Ok(sibling(
        &partition.key,
        &format!(".{}.summary.json", partition.snapshot),
    ))
}

/// The served summaries of `partitions`, as their prefixes' bakes kept them.
async fn summaries(
    reader: &R2ObjectStorage,
    partitions: &[Partition],
) -> anyhow::Result<Vec<ServedSummary>> {
    let mut out = Vec::with_capacity(partitions.len());
    for partition in partitions {
        let key = summary_key(partition)?;
        out.push(
            serde_json::from_slice(&reader.get_object_bytes(&key).await?)
                .with_context(|| format!("the served summary {key}"))?,
        );
    }
    Ok(out)
}

/// What a prefix's own gate kept beside its archive.
#[derive(Debug, Serialize, Deserialize)]
struct PartitionGate {
    /// The tile properties, the feature id first.
    columns: Vec<String>,
    /// The bake recipe (`bake_inputs`) the archive was baked under.
    recipe_inputs: String,
    /// The served ids the maxzoom tiles may miss: sub-pixel at `render_max_zoom` (ADR-0262).
    subpixel: Vec<String>,
}

/// The merge's evidence, written to R2 beside the merged archive.
#[derive(Debug, Serialize, Deserialize)]
pub struct MergeEvidence {
    /// Whether every gate passed; the release publishes nothing else.
    pub passed: bool,
    /// Where this evidence is kept (beside the merged archive), which the release reads.
    pub evidence_key: String,
    /// The served head the merge took the prefixes' archives for: the snapshot the release names.
    pub snapshot: String,
    /// Why a gate refused, when one did.
    pub refusal: Option<String>,
    /// The merged archive's R2 key.
    pub merged_key: String,
    /// The partitions it holds, by prefix.
    pub partitions: Vec<Partition>,
    /// The tile properties, the feature id first.
    pub columns: Vec<String>,
    /// The recipe digest the release records (`recipe_digest`).
    pub recipe: String,
    /// The SHA-256 of the sorted served id hashes (`ServedIds::digest`).
    pub ids_digest: Option<String>,
    /// The ids the maxzoom tiles were allowed to miss.
    pub subpixel: Vec<String>,
    /// The first-release equivalence verdict, or why it was skipped (`tile_equivalence::skipped`).
    pub equivalence: Value,
}

fn cache_key(unit: &str, tail: &str) -> anyhow::Result<String> {
    ensure!(
        !unit.is_empty()
            && unit
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
        "{unit:?} is not a unit key"
    );
    Ok(format!("{CACHE_ROOT}/{unit}/{tail}"))
}

fn sibling(key: &str, suffix: &str) -> String {
    format!("{}{suffix}", key.trim_end_matches(".pmtiles"))
}

/// The cached archive of `prefix`: named after the SHA-256 of its served CSV and the recipe, so a
/// prefix whose rows and recipe did not move names the archive already there (root ADR-0618 §3).
fn partition_key(
    unit: &str,
    prefix: &str,
    csv: &Path,
    recipe_inputs: &str,
) -> anyhow::Result<String> {
    ensure!(
        !prefix.is_empty() && prefix.bytes().all(|byte| byte.is_ascii_alphanumeric()),
        "{prefix:?} is not a prefix"
    );
    let mut hash = Sha256::new();
    hash.update(recipe_inputs.as_bytes());
    hash.update([0]);
    let mut file = File::open(csv).with_context(|| format!("{}", csv.display()))?;
    let mut buffer = vec![0_u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    cache_key(
        unit,
        &format!("partitions/{prefix}/{:x}.pmtiles", hash.finalize()),
    )
}

/// The merged archive of `partitions`: named after the partition keys it holds.
fn merged_key(unit: &str, partitions: &[Partition]) -> anyhow::Result<String> {
    let mut hash = Sha256::new();
    for partition in partitions {
        hash.update(partition.key.as_bytes());
        hash.update([0]);
    }
    cache_key(unit, &format!("merged/{:x}.pmtiles", hash.finalize()))
}

fn ids_bytes(ids: &ServedIds) -> Vec<u8> {
    ids.sorted
        .iter()
        .flat_map(|hash| hash.to_le_bytes())
        .collect()
}

fn ids_of(bytes: &[u8]) -> anyhow::Result<Vec<u128>> {
    let (hashes, rest) = bytes.as_chunks::<16>();
    ensure!(rest.is_empty(), "an id file is not whole id hashes");
    Ok(hashes
        .iter()
        .map(|hash| u128::from_le_bytes(*hash))
        .collect())
}

/// The tile derivative bucket's writer and reader.
fn storage() -> anyhow::Result<(R2ObjectStorage, R2ObjectStorage)> {
    let config = TileDerivativeR2Config::from_env()?;
    Ok((
        R2ObjectStorage::from_config(config.writer.clone()),
        R2ObjectStorage::from_config(config.reader_config()),
    ))
}

/// Uploads `path` create-only to `key` and reads it back, unless `key` is there: a side file is
/// named after what it says (the archive's rows and recipe, or a snapshot), so the one there is the
/// one a run that stopped before its archive left.
async fn put(
    (writer, reader): (&R2ObjectStorage, &R2ObjectStorage),
    key: &str,
    path: &Path,
) -> anyhow::Result<()> {
    if !reader.object_exists(key).await? {
        let _ = create_only_upload_and_rehash(writer, reader, path, key).await?;
    }
    Ok(())
}

/// Copies the object `key` to `path` by ranged reads.
async fn download(reader: &R2ObjectStorage, key: &str, path: &Path) -> anyhow::Result<()> {
    let mut source = reader
        .open_seekable_object(key, DOWNLOAD_CHUNK_BYTES)
        .await
        .with_context(|| format!("the cached object {key}"))?;
    let target = path.to_owned();
    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        let mut out = BufWriter::with_capacity(1 << 20, File::create(&target)?);
        std::io::copy(&mut source, &mut out)?;
        out.into_inner()
            .map_err(|error| error.into_error())?
            .sync_all()?;
        Ok(())
    })
    .await
    .context("the download stopped")?
}

/// The settings of one asset step: the configured unit and its contract, with the handoff it reads
/// (none for the merge and the release, which read the prefixes' archives) and the idempotency keys
/// of the run that started it.
fn step_config(
    (handoff, summary): (PathBuf, PathBuf),
    run_id: &str,
) -> anyhow::Result<(Config, BakeContract)> {
    ensure!(
        !run_id.is_empty()
            && run_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "{run_id:?} is not a run id"
    );
    let (config, contract) = with_contract(Config::from_env_parts(
        (handoff, summary.clone()),
        (
            format!("tile-assets-{run_id}-build"),
            format!("tile-assets-{run_id}-promote"),
        ),
    )?)?;
    Ok((config, contract))
}

/// The unit's served summary at the head `snapshot` of its prefixes' ones, each read at the
/// snapshot its archive was baked from: one edition, one CRS; the rows and parts of every prefix (a
/// part named under its prefix), and the newest edit any prefix folds.
fn unit_summary(
    unit: &str,
    partitions: &[Partition],
    summaries: Vec<ServedSummary>,
    snapshot: &str,
) -> anyhow::Result<ServedSummary> {
    ensure!(
        partitions.len() == summaries.len(),
        "a summary per partition"
    );
    let mut whole: Option<ServedSummary> = None;
    let mut parts = Vec::new();
    for (partition, summary) in partitions.iter().zip(summaries) {
        let prefix = &partition.prefix;
        summary.validate(unit)?;
        ensure!(
            summary.canonical_iceberg_snapshot_id == partition.snapshot,
            "prefix {prefix}'s summary is of snapshot {}, not {}",
            summary.canonical_iceberg_snapshot_id,
            partition.snapshot
        );
        ensure!(
            summary.served_row_count == partition.rows,
            "prefix {prefix} holds {} rows, its summary {}",
            partition.rows,
            summary.served_row_count
        );
        for part in summary.handoff_parts.iter().flatten() {
            parts.push(HandoffPart {
                path: format!("{prefix}/{}", part.path),
                ..part.clone()
            });
        }
        let Some(whole) = &mut whole else {
            whole = Some(summary);
            continue;
        };
        ensure!(
            (
                &summary.schema_version,
                &summary.source_snapshot_id,
                summary.geometry_srid,
                &summary.feature_id_property,
            ) == (
                &whole.schema_version,
                &whole.source_snapshot_id,
                whole.geometry_srid,
                &whole.feature_id_property,
            ),
            "prefix {prefix} was read from edition {:?} (EPSG:{}), not {:?} (EPSG:{})",
            summary.source_snapshot_id,
            summary.geometry_srid,
            whole.source_snapshot_id,
            whole.geometry_srid
        );
        whole.served_row_count += summary.served_row_count;
        whole.edits_through_change_seq = whole
            .edits_through_change_seq
            .max(summary.edits_through_change_seq);
    }
    // The prefixes' rows are the head's (`behind` found none behind): the release names the head.
    let mut whole = whole.context("no partition")?;
    // A v1 handoff is one file and names no parts: its unit is baked whole, as one prefix.
    if whole.handoff_parts.is_some() {
        whole.handoff_parts = Some(parts);
    } else {
        ensure!(
            partitions.len() == 1,
            "unit {unit} hands off one file, so it is baked as one prefix, not {}",
            partitions.len()
        );
    }
    snapshot.clone_into(&mut whole.canonical_iceberg_snapshot_id);
    whole.validate(unit)?;
    Ok(whole)
}

fn fresh_work(config: &Config, label: &str) -> anyhow::Result<PathBuf> {
    let work = config
        .work_root
        .join(format!("{}-{label}-{}", config.unit_key, Uuid::now_v7()));
    std::fs::create_dir_all(work.join("tmp"))
        .with_context(|| format!("work directory {}", work.display()))?;
    Ok(work)
}

/// Bakes the prefix `prefix` from its handoff (`handoff`, `summary`), unless R2 holds its archive.
///
/// # Errors
/// The handoff, the active release or R2 cannot be read, the bake fails, or its own maxzoom gate
/// refuses it.
pub async fn bake_partition(
    (prefix, input_version): (&str, &str),
    (handoff, summary): (PathBuf, PathBuf),
    run_id: &str,
) -> anyhow::Result<Partition> {
    let (config, contract) = step_config((handoff, summary.clone()), run_id)?;
    let served: ServedSummary =
        serde_json::from_str(&std::fs::read_to_string(&summary)?).context("served summary")?;
    served.validate(&config.unit_key)?;
    let pool = ledger_pool::connect(&settings::load::<Database>()?.url).await?;
    let active = read_active_static(&pool, &config).await?;
    pool.close().await;
    let work = fresh_work(&config, prefix)?;
    let served = Arc::new(served);
    let (columns, ids) = {
        let (served, handoff, csv) = (
            served.clone(),
            config.served_handoff.clone(),
            work.join("served.csv"),
        );
        tokio::task::spawn_blocking(move || -> anyhow::Result<(Vec<String>, ServedIds)> {
            let out = BufWriter::with_capacity(1 << 20, File::create(&csv)?);
            let prepared = prepare_handoff(&served, &handoff, out)?;
            prepared
                .csv
                .into_inner()
                .map_err(|error| error.into_error())?
                .sync_all()?;
            Ok((prepared.columns, prepared.ids))
        })
        .await
        .context("the handoff reader stopped")??
    };
    let srid = served.geometry_srid;
    let recipe_inputs = bake_inputs(&contract.images, srid, &active.layer, &columns, &config);
    let key = partition_key(
        &config.unit_key,
        prefix,
        &work.join("served.csv"),
        &recipe_inputs,
    )?;
    let (writer, reader) = storage()?;
    let rows = ids.len();
    let cached = reader.object_exists(&key).await?;
    if !cached {
        bake_unit(
            &config,
            &contract.images,
            &work,
            &columns,
            srid,
            &active.layer,
        )
        .await?;
        let archive = work.join("unit.pmtiles");
        let gate = {
            let (archive, layer, columns_for_gate, handoff, served) = (
                archive.clone(),
                active.layer.clone(),
                columns.clone(),
                config.served_handoff.clone(),
                served.clone(),
            );
            tokio::task::spawn_blocking(move || -> anyhow::Result<(IdGate, ServedIds)> {
                let render_max_zoom = layer.render_max_zoom;
                let gate = gate_archive(
                    &archive,
                    &layer,
                    &columns_for_gate,
                    &ids,
                    |missing| classify_missing(&served, &handoff, missing, render_max_zoom),
                    &mut |_: u64, _: &str| -> anyhow::Result<()> { Ok(()) },
                )?;
                Ok((gate, ids))
            })
            .await
            .context("the prefix gate stopped")??
        };
        let (gate, ids) = gate;
        // The side files first: the archive's presence says its prefix is whole.
        let ids_file = work.join("ids.bin");
        std::fs::write(&ids_file, ids_bytes(&ids))?;
        put((&writer, &reader), &sibling(&key, ".ids"), &ids_file).await?;
        let gate_file = work.join("gate.json");
        std::fs::write(
            &gate_file,
            serde_json::to_vec(&PartitionGate {
                columns,
                recipe_inputs,
                subpixel: gate.subpixel,
            })?,
        )?;
        put((&writer, &reader), &sibling(&key, ".gate.json"), &gate_file).await?;
        let _ = create_only_upload_and_rehash(&writer, &reader, &archive, &key).await?;
    }
    if let Err(error) = std::fs::remove_dir_all(&work) {
        tracing::warn!(path = %work.display(), error = %error, "failed to remove the prefix work directory");
    }
    let partition = Partition {
        prefix: prefix.to_owned(),
        key,
        rows,
        baked: !cached,
        snapshot: served.canonical_iceberg_snapshot_id.clone(),
        input_version: input_version.to_owned(),
    };
    put((&writer, &reader), &summary_key(&partition)?, &summary).await?;
    println!(
        "lakehouse-tile-partition-json {}",
        serde_json::to_string(&partition)?
    );
    Ok(partition)
}

/// Merges `partitions` into one archive (unless R2 holds the merge of the same archives) and gates it
/// as the unit's release of the served `head`; writes the evidence to R2 beside the merged archive,
/// one per head, and returns it.
///
/// # Errors
/// R2 or the active release cannot be read, or the merge fails. A gate that refuses, or a prefix
/// behind the head, is not an error: the evidence says it.
#[allow(clippy::too_many_lines)]
pub async fn merge_partitions(
    mut partitions: Vec<Partition>,
    head: &Head,
    run_id: &str,
) -> anyhow::Result<MergeEvidence> {
    let (config, _contract) = step_config((PathBuf::new(), PathBuf::new()), run_id)?;
    partitions.sort_by(|a, b| a.prefix.cmp(&b.prefix));
    let (writer, reader) = storage()?;
    let merged = merged_key(&config.unit_key, &partitions)?;
    ensure!(
        !head.snapshot.is_empty() && head.snapshot.bytes().all(|byte| byte.is_ascii_digit()),
        "{:?} is not a snapshot id",
        head.snapshot
    );
    let evidence_key = sibling(&merged, &format!(".{}.evidence.json", head.snapshot));
    if reader.object_exists(&evidence_key).await? {
        let evidence: MergeEvidence =
            serde_json::from_slice(&reader.get_object_bytes(&evidence_key).await?)?;
        println!(
            "lakehouse-tile-merge-json {}",
            serde_json::to_string(&evidence)?
        );
        return Ok(evidence);
    }
    let mut evidence = MergeEvidence {
        passed: false,
        refusal: None,
        evidence_key: evidence_key.clone(),
        snapshot: head.snapshot.clone(),
        merged_key: merged.clone(),
        partitions,
        columns: Vec::new(),
        recipe: String::new(),
        ids_digest: None,
        subpixel: Vec::new(),
        equivalence: Value::Null,
    };
    let work = fresh_work(&config, "merge")?;
    if let Some(why) = behind(head, &evidence.partitions) {
        evidence.refusal = Some(format!("not every prefix is at the head's version: {why}"));
    } else {
        gate_merge(&config, run_id, (&writer, &reader), &work, &mut evidence).await?;
    }
    let evidence_file = work.join("evidence.json");
    std::fs::File::create(&evidence_file)?.write_all(&serde_json::to_vec(&evidence)?)?;
    put((&writer, &reader), &evidence_key, &evidence_file).await?;
    if let Err(error) = std::fs::remove_dir_all(&work) {
        tracing::warn!(path = %work.display(), error = %error, "failed to remove the merge work directory");
    }
    println!(
        "lakehouse-tile-merge-json {}",
        serde_json::to_string(&evidence)?
    );
    Ok(evidence)
}

/// The merge and every gate of a release over it, into `evidence`.
async fn gate_merge(
    config: &Config,
    run_id: &str,
    (writer, reader): (&R2ObjectStorage, &R2ObjectStorage),
    work: &Path,
    evidence: &mut MergeEvidence,
) -> anyhow::Result<()> {
    let partitions = &evidence.partitions;
    let served = unit_summary(
        &config.unit_key,
        partitions,
        summaries(reader, partitions).await?,
        &evidence.snapshot,
    )?;
    let mut hashes = Vec::with_capacity(served.served_row_count);
    let mut subpixel = BTreeMap::new();
    let mut gates = Vec::with_capacity(partitions.len());
    for partition in partitions {
        hashes.extend(ids_of(
            &reader
                .get_object_bytes(&sibling(&partition.key, ".ids"))
                .await?,
        )?);
        let gate: PartitionGate = serde_json::from_slice(
            &reader
                .get_object_bytes(&sibling(&partition.key, ".gate.json"))
                .await?,
        )?;
        for id in &gate.subpixel {
            subpixel.insert(id_hash(id), id.clone());
        }
        gates.push(gate);
    }
    let first = gates.first().context("no partition gate")?;
    ensure!(
        gates
            .iter()
            .all(|gate| gate.columns == first.columns && gate.recipe_inputs == first.recipe_inputs),
        "the partitions were baked under different recipes or properties"
    );
    let (columns, recipe_inputs) = (first.columns.clone(), first.recipe_inputs.clone());
    let ids = ServedIds::from_hashes(hashes)
        .map_err(|hash| anyhow::anyhow!("two prefixes serve the id hash {hash:x}"))?;
    let target = work.join("merged.pmtiles");
    // The same archives were merged before (another head with the same rows): the gates run again
    // over that merge; the archives are not merged again (root ADR-0618 §2).
    let merged_before = reader.object_exists(&evidence.merged_key).await?;
    if merged_before {
        download(reader, &evidence.merged_key, &target).await?;
    } else {
        let mut archives = Vec::with_capacity(partitions.len());
        for partition in partitions {
            let archive = work.join(format!("{}.pmtiles", partition.prefix));
            download(reader, &partition.key, &archive).await?;
            archives.push(archive);
        }
        let (inputs, out) = (archives.clone(), target.clone());
        let deadline = std::time::Instant::now() + config.tool_timeout;
        tokio::task::spawn_blocking(move || pmtiles_merge::merge_archives(&inputs, &out, deadline))
            .await
            .context("the merge stopped")??;
        for archive in &archives {
            std::fs::remove_file(archive)?;
        }
    }
    let pool = ledger_pool::connect(&settings::load::<Database>()?.url).await?;
    let active = read_active_static(&pool, config).await?;
    pool.close().await;
    let samples = SampleContract::parse(tile_equivalence::SAMPLE_CONTRACT_JSON)?;
    let classify: Classify = Box::new(move |missing: &[u128]| {
        let mut out = Missing::default();
        for hash in missing {
            match subpixel.get(hash) {
                Some(id) => out.subpixel.push(id.clone()),
                None => out.unexplained.push(format!("{hash:032x}")),
            }
        }
        out.subpixel.sort_unstable();
        Ok(out)
    });
    let gated = gate_built(
        config,
        &format!("merge-{run_id}"),
        target,
        (columns.clone(), ids),
        (&active.layer, compared_with(&active)),
        &samples,
        classify,
    )
    .await;
    evidence.columns = columns;
    evidence.recipe = recipe_digest(&recipe_inputs);
    match gated {
        Ok(gated) => {
            evidence.equivalence = match &gated.equivalence {
                Some((outcome, file)) => {
                    // The whole evidence outlives the task: it goes to R2 beside the archive.
                    let key = sibling(
                        &evidence.merged_key,
                        &format!(".{}.equivalence.json", evidence.snapshot),
                    );
                    put((writer, reader), &key, file).await?;
                    tile_equivalence::verdict(outcome, &key)?
                }
                None => tile_equivalence::skipped(active.origin).unwrap_or_default(),
            };
            if !merged_before {
                let _ = create_only_upload_and_rehash(
                    writer,
                    reader,
                    &gated.archive,
                    &evidence.merged_key,
                )
                .await?;
            }
            evidence.passed = true;
            evidence.ids_digest = Some(gated.ids.digest);
            evidence.subpixel = gated.ids.subpixel;
        }
        Err(error) => evidence.refusal = Some(format!("{error:#}")),
    }
    Ok(())
}

/// Publishes the merged archive whose evidence is `evidence_key` as the unit's release of the head
/// the merge took it for.
///
/// Whether it published: nothing to do when the active release already shows the snapshot under
/// the recipe.
///
/// # Errors
/// The evidence did not pass, the active release moved since, or the build, its upload or the
/// promotion is refused.
pub async fn release(evidence_key: &str, run_id: &str) -> anyhow::Result<bool> {
    let (config, _contract) = step_config((PathBuf::new(), PathBuf::new()), run_id)?;
    let (_writer, reader) = storage()?;
    let evidence: MergeEvidence =
        serde_json::from_slice(&reader.get_object_bytes(evidence_key).await?)
            .with_context(|| format!("the merge evidence {evidence_key}"))?;
    ensure!(
        evidence.passed,
        "the merge's gates refused {}: {}",
        evidence.merged_key,
        evidence.refusal.as_deref().unwrap_or("no reason recorded")
    );
    ensure!(
        evidence.evidence_key == evidence_key,
        "{evidence_key} holds the evidence of {}",
        evidence.evidence_key
    );
    let served = unit_summary(
        &config.unit_key,
        &evidence.partitions,
        summaries(&reader, &evidence.partitions).await?,
        &evidence.snapshot,
    )?;
    let pool = ledger_pool::connect(&settings::load::<Database>()?.url).await?;
    let active = read_active_static(&pool, &config).await?;
    if active.shows(&served.canonical_iceberg_snapshot_id, &evidence.recipe) {
        unchanged(&config.unit_key, &active.snapshot);
        return Ok(false);
    }
    // The merged archive's bytes as stored: the release copies it server-side and checks the copy
    // against them (W140), so the task reads it once and writes nothing to R2 but the copy request.
    let rehash = reader
        .read_object_sha256_and_size_by_rehash(&evidence.merged_key)
        .await
        .with_context(|| format!("the merged archive {}", evidence.merged_key))?
        .with_context(|| format!("the merged archive {} is gone", evidence.merged_key))?;
    let (archive_key, rehash) = (evidence.merged_key.as_str(), &rehash);
    let id_gate = IdGate {
        digest: evidence
            .ids_digest
            .clone()
            .context("passing evidence names its id digest")?,
        subpixel: evidence.subpixel.clone(),
    };
    let (layer, compare_with) = (&active.layer, compared_with(&active));
    let skipped = tile_equivalence::skipped(active.origin).unwrap_or_default();
    let facts = Facts::of(&served);
    let published = publish(
        &config,
        &pool,
        &active,
        &served,
        evidence.recipe.clone(),
        |build_job_id| {
            let (config, id_gate, equivalence, facts) =
                (&config, &id_gate, evidence.equivalence.clone(), &facts);
            async move {
                upload_gated(
                    config,
                    &Upload {
                        label: build_job_id.to_string(),
                        release_id: static_release_id_for_build(build_job_id),
                        file_asset_id: static_file_asset_id_for_build(build_job_id),
                        kind: "lakehouse_bake",
                        build_job_id: Some(build_job_id),
                        layer,
                        compare_with,
                        skipped,
                    },
                    (
                        Archive::Stored {
                            key: archive_key,
                            rehash,
                        },
                        id_gate,
                    ),
                    equivalence,
                    facts,
                )
                .await
            }
        },
    )
    .await;
    pool.close().await;
    published.map(|()| true)
}

#[cfg(test)]
#[path = "lakehouse_tile_bake_assets_tests.rs"]
mod tests;
