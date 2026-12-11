//! Bake, gate and upload one archive: what a lakehouse bake and a unit's birth (root ADR-0374)
//! share once the handoff is prepared.

use super::*;
use foundation_outbox::object_storage::{
    create_only_copy_and_rehash, CreateOnlyCopyObjectRequest, StreamingObjectRehash,
    SINGLE_COPY_MAX_BYTES,
};

/// What the bake produced before anything is written: the archive, the maxzoom id gate (the SHA-256
/// of its id hashes and the sub-pixel ids it allowed to be missing, ADR-0262), and — when the active release came from another oven — the first-release equivalence
/// outcome with the file its whole evidence was written to.
pub(super) struct Gated {
    pub(super) archive: PathBuf,
    pub(super) ids: IdGate,
    pub(super) equivalence: Option<(tile_equivalence::Equivalence, PathBuf)>,
}

/// Bakes and runs every gate, writing nothing but the work directory and the equivalence evidence
/// (named after `label`) beside it.
#[allow(clippy::too_many_arguments)]
pub(super) async fn bake_and_gate(
    config: &Config,
    images: &ImageSet,
    label: &str,
    work: &Path,
    (columns, ids, partitions): Prepared,
    (layer, compare_with): (&ServedLayer, Option<&str>),
    samples: &SampleContract,
    summary: Arc<ServedSummary>,
) -> anyhow::Result<Gated> {
    let archive = build_archive(
        config,
        images,
        work,
        &columns,
        summary.geometry_srid,
        layer,
        partitions,
    )
    .await?;
    let handoff = config.served_handoff.clone();
    let render_max_zoom = layer.render_max_zoom;
    let classify = Box::new(move |missing: &[u128]| {
        classify_missing(&summary, &handoff, missing, render_max_zoom)
    });
    gate_built(
        config,
        label,
        archive,
        (columns, ids),
        (layer, compare_with),
        samples,
        classify,
    )
    .await
}

/// How the gate names the served ids the maxzoom tiles miss (ADR-0262): from the handoff's rows, or
/// from what each prefix's own gate found (root ADR-0618 §2).
pub(super) type Classify = Box<dyn FnOnce(&[u128]) -> anyhow::Result<Missing> + Send>;

/// Every gate over an archive already built: the tile byte budget, the maxzoom id gate and — when
/// the active release came from another oven — the first-release equivalence, whose whole
/// evidence is written beside the work root under `label`.
pub(super) async fn gate_built(
    config: &Config,
    label: &str,
    archive: PathBuf,
    (columns, ids): (Vec<String>, ServedIds),
    (layer, compare_with): (&ServedLayer, Option<&str>),
    samples: &SampleContract,
    classify: Classify,
) -> anyhow::Result<Gated> {
    let (id_gate, collector, ids) = {
        let (archive, layer) = (archive.clone(), layer.clone());
        let mut collector = SampleCollector::new(samples, &config.unit_key);
        let budget = config.tile_bytes_budget;
        tokio::task::spawn_blocking(move || {
            let largest = gate::tile_bytes_gate(&archive, budget)?;
            let largest: Vec<String> = largest
                .iter()
                .map(|(zoom, (bytes, _))| format!("z{zoom}:{bytes}"))
                .collect();
            println!("lakehouse-tile-bake-largest-tiles {}", largest.join(" "));
            let gate = gate_archive(
                &archive,
                &layer,
                &columns,
                &ids,
                classify,
                &mut |tile, id| collector.observe(tile, id),
            )?;
            anyhow::Ok((gate, collector, ids))
        })
        .await
        .context("the archive gate stopped")??
    };
    let Some(active_key) = compare_with else {
        return Ok(Gated {
            archive,
            ids: id_gate,
            equivalence: None,
        });
    };
    let storage = TileDerivativeR2Config::from_env()?;
    // The active archive is read by range: its directory and the sampled tiles, never whole.
    let active_reader = R2ObjectStorage::from_config(storage.reader_config())
        .open_seekable_object(active_key, EQUIVALENCE_READ_CHUNK_BYTES)
        .await
        .with_context(|| format!("the active archive {active_key}"))?;
    let (new_archive, layer, samples) = (archive.clone(), layer.clone(), samples.clone());
    let outcome = tokio::task::spawn_blocking(move || {
        tile_equivalence::first_release_gate(
            active_reader,
            File::open(&new_archive)?,
            &samples,
            (&layer.source_layer, &layer.feature_id_property),
            (layer.tile_min_zoom, layer.tile_max_zoom),
            &collector,
            &ids,
        )
    })
    .await
    .context("the equivalence gate stopped")??;
    // Beside the work directory, which is removed: the whole evidence outlives the bake.
    let evidence_file = config.work_root.join(format!(
        "{}-first-release-equivalence-{label}.json",
        config.unit_key
    ));
    std::fs::write(&evidence_file, serde_json::to_vec_pretty(&outcome)?)
        .with_context(|| format!("equivalence evidence {}", evidence_file.display()))?;
    Ok(Gated {
        archive,
        ids: id_gate,
        equivalence: Some((outcome, evidence_file)),
    })
}

/// ADR-0253: bakes and gates the snapshot like a bake, then stops — no build row, no upload, no
/// promotion, no fold — and prints what a person needs before the contract serves the edition.
pub(super) async fn rehearse(
    config: &Config,
    images: &ImageSet,
    work: &Path,
    prepared: Prepared,
    target: (&ServedLayer, Option<&str>),
    samples: &SampleContract,
    summary: Arc<ServedSummary>,
) -> anyhow::Result<()> {
    let label = format!("rehearsal-{}", Uuid::now_v7());
    let gated = bake_and_gate(
        config,
        images,
        &label,
        work,
        prepared,
        target,
        samples,
        summary.clone(),
    )
    .await?;
    let pmtiles_bytes = std::fs::metadata(&gated.archive)?.len();
    let equivalence = gated.equivalence.as_ref().map(|(outcome, file)| {
        serde_json::json!({
            "passed": outcome.passed(),
            "evidence": file.display().to_string(),
            "counts": outcome.refusal(),
        })
    });
    println!(
        "lakehouse-tile-bake-rehearsal unit={} gold_snapshot={} served_row_count={} pmtiles_bytes={pmtiles_bytes} maxzoom_feature_id_hashes_sha256={} maxzoom_subpixel_ids={} first_release_equivalence={}",
        config.unit_key,
        summary.canonical_iceberg_snapshot_id,
        summary.served_row_count,
        gated.ids.digest,
        serde_json::to_string(&gated.ids.subpixel)?,
        serde_json::to_string(&equivalence)?
    );
    Ok(())
}

/// The active release a bake compares against, unless it is itself a lakehouse bake.
pub(super) fn compared_with(active: &ActiveStatic) -> Option<&str> {
    tile_equivalence::skipped(active.origin)
        .is_none()
        .then_some(active.pmtiles_object_key.as_str())
}

/// Refuses, before anything is baked, a bake whose first-release equivalence gate could not read
/// its own archive: the gate matches features by id at the zooms both archives carry, and a unit
/// with a `low_zoom_generalization` keeps its id only at its maxzoom. 2026-11-12 00:08Z..01:15Z the
/// zoning bake held the whole spark pool for 67 minutes, baked all 15 partitions and then stopped at
/// "a sampled feature has no zone_id".
pub(super) fn ensure_comparable(
    unit: &str,
    compare_with: Option<&str>,
    generalization: Option<&LowZoomGeneralization>,
) -> anyhow::Result<()> {
    ensure!(
        compare_with.is_none() || generalization.is_none(),
        "the active {unit} release was not baked from the lakehouse, so the first-release          equivalence gate would compare it, but {unit}'s low_zoom_generalization keeps no feature          id below its maxzoom for the gate to match; nothing was baked"
    );
    Ok(())
}

/// What one upload is: its preallocated identities, the evidence kind and the build it belongs to
/// (none for a unit's birth, root ADR-0374), and what its archive is gated against.
pub(super) struct Upload<'a> {
    pub(super) label: String,
    pub(super) release_id: VectorTileReleaseId,
    pub(super) file_asset_id: FileAssetId,
    pub(super) kind: &'static str,
    pub(super) build_job_id: Option<VectorTileBuildJobId>,
    pub(super) layer: &'a ServedLayer,
    pub(super) compare_with: Option<&'a str>,
    /// The equivalence evidence when nothing is compared.
    pub(super) skipped: Value,
}

pub(super) async fn bake_and_upload(
    config: &Config,
    images: &ImageSet,
    upload: Upload<'_>,
    work: &Path,
    prepared: Prepared,
    samples: &SampleContract,
    summary: Arc<ServedSummary>,
) -> anyhow::Result<(BuildEvidenceDigest, ValidatedPmtilesArtifact)> {
    let Gated {
        archive,
        ids: id_gate,
        equivalence,
    } = bake_and_gate(
        config,
        images,
        &upload.label,
        work,
        prepared,
        (upload.layer, upload.compare_with),
        samples,
        summary.clone(),
    )
    .await?;
    let equivalence = match &equivalence {
        Some((outcome, file)) => tile_equivalence::verdict(outcome, &file.display().to_string())?,
        None => upload.skipped.clone(),
    };
    upload_gated(
        config,
        &upload,
        (Archive::File(&archive), &id_gate),
        equivalence,
        &Facts::of(&summary),
    )
    .await
}

/// What a release's evidence says about the rows it was baked from.
pub(super) struct Facts {
    pub(super) gold_snapshot: String,
    pub(super) source_snapshot_id: Option<String>,
    pub(super) served_summary_schema: String,
    pub(super) edits_through_change_seq: u64,
    pub(super) served_row_count: usize,
}

impl Facts {
    pub(super) fn of(summary: &ServedSummary) -> Self {
        Self {
            gold_snapshot: summary.canonical_iceberg_snapshot_id.clone(),
            source_snapshot_id: summary.source_snapshot_id.clone(),
            served_summary_schema: summary.schema_version.clone(),
            edits_through_change_seq: summary.edits_through_change_seq,
            served_row_count: summary.served_row_count,
        }
    }
}

/// Where a gated archive's bytes are when it is published.
pub(super) enum Archive<'a> {
    /// The task's own file: uploaded.
    File(&'a Path),
    /// An object already in the tile derivatives bucket (the merge's archive), with its bytes'
    /// rehash: copied server-side, so publishing it sends no byte out of the task (W140: the
    /// release re-uploaded the merged archive it had just downloaded, 8.8 GB of internet egress a
    /// national parcel bake on 2026-12-10).
    Stored {
        key: &'a str,
        rehash: &'a StreamingObjectRehash,
    },
}

/// Uploads (or copies) a gated archive create-only to its release key and rehashes it, and digests the
/// evidence the build result records: the maxzoom id gate and the first-release equivalence verdict
/// (`upload.skipped` when the active release came from this oven).
pub(super) async fn upload_gated(
    config: &Config,
    upload: &Upload<'_>,
    (archive, id_gate): (Archive<'_>, &IdGate),
    equivalence: Value,
    facts: &Facts,
) -> anyhow::Result<(BuildEvidenceDigest, ValidatedPmtilesArtifact)> {
    let storage = TileDerivativeR2Config::from_env()?;
    let release_id = upload.release_id;
    let object_key = storage.release_key(&config.unit_key, &release_id.to_string())?;
    ensure!(
        object_key == static_release_pmtiles_object_key(&config.unit_key, release_id),
        "the storage prefix does not produce the release-addressed key"
    );
    let reader = R2ObjectStorage::from_config(storage.reader_config());
    let writer = R2ObjectStorage::from_config(storage.writer);
    let verified = match archive {
        Archive::File(path) => {
            create_only_upload_and_rehash(&writer, &reader, path, &object_key).await?
        }
        Archive::Stored { key, rehash } => create_only_copy_and_rehash(
            &writer,
            &reader,
            CreateOnlyCopyObjectRequest {
                source_key: key.to_owned(),
                destination_key: object_key.clone(),
                size_bytes: rehash.size_bytes,
                single_copy_max_bytes: SINGLE_COPY_MAX_BYTES,
            },
            rehash,
        )
        .await
        .with_context(|| format!("create-only PMTiles copy of {key} to {object_key} failed"))?,
    };
    let source_id = static_release_martin_source_id(&config.unit_key, release_id);
    let evidence = serde_json::to_vec(&serde_json::json!({
        "schema_version": 2,
        "kind": upload.kind,
        "build_job_id": upload.build_job_id.map(|id| id.to_string()),
        "release_id": release_id.to_string(),
        "gold_snapshot": facts.gold_snapshot,
        "source_snapshot_id": facts.source_snapshot_id,
        "served_summary_schema": facts.served_summary_schema,
        "edits_through_change_seq": facts.edits_through_change_seq,
        "served_row_count": facts.served_row_count,
        "maxzoom_feature_id_hashes_sha256": id_gate.digest,
        "maxzoom_subpixel_ids": id_gate.subpixel,
        "first_release_equivalence": equivalence,
        "pmtiles_sha256": verified.checksum_sha256,
        "pmtiles_bytes": verified.size_bytes,
    }))?;
    Ok((
        BuildEvidenceDigest::new(format!("{:x}", Sha256::digest(evidence)))
            .map_err(anyhow::Error::msg)?,
        ValidatedPmtilesArtifact {
            release_id,
            file_asset_id: upload.file_asset_id,
            object_key,
            tiles_url_template: RuntimeTilesUrlTemplate::new(format!(
                "{}/{source_id}/{{z}}/{{x}}/{{y}}",
                config.public_tiles_base_url
            ))
            .map_err(anyhow::Error::msg)?,
            checksum: PmtilesChecksum::new(verified.checksum_sha256).map_err(anyhow::Error::msg)?,
            size_bytes: verified.size_bytes,
        },
    ))
}

/// Starts a build of `summary`'s snapshot over the active release, records what `build` gives (a
/// failure too), promotes it, and only then lets the edit store forget the edits the snapshot folds:
/// what every bake that publishes shares, the host's one-pass bake and the release of root ADR-0618 §2.
pub(super) async fn publish<F, Fut>(
    config: &Config,
    pool: &PgPool,
    active: &ActiveStatic,
    summary: &ServedSummary,
    recipe: String,
    build: F,
) -> anyhow::Result<()>
where
    F: FnOnce(VectorTileBuildJobId) -> Fut,
    Fut: std::future::Future<
        Output = anyhow::Result<(BuildEvidenceDigest, ValidatedPmtilesArtifact)>,
    >,
{
    let uow = Arc::new(
        PgCatalogUnitOfWork::new(pool.clone())
            .with_runtime_manifest_publication(RuntimeManifestPublicationCapability::enabled()),
    );
    let lifecycle = VectorTileBuildLifecycle::new(uow.clone());
    let build_job_id = lifecycle
        .start_lakehouse_bake(StartLakehouseBakeCommand {
            unit_key: config.unit_key.clone(),
            input_release_id: active.release_id,
            canonical_iceberg_snapshot_id: CanonicalIcebergSnapshotId::new(
                summary.canonical_iceberg_snapshot_id.clone(),
            )
            .map_err(anyhow::Error::msg)?,
            idempotency_key: config.build_idempotency_key.clone(),
            operator_staff_id: config.operator_staff_id,
            // ADR-0133 §5: the parcels bake binds the Silver snapshot it read. The matching
            // verdict that once had to pass first is shelved (root ADR-0645 §8).
            silver_source: summary.bound_silver_snapshot().map(|snapshot| {
                catalog_application::ports::LakehouseBakeSilverSource {
                    source_snapshot_id: snapshot.to_owned(),
                }
            }),
            bake_inputs_sha256: Some(recipe),
            tile_max_zoom: (active.layer.tile_max_zoom != active.served_tile_zoom.1)
                .then_some(active.layer.tile_max_zoom),
        })
        .await?;

    let built = build(build_job_id).await;
    let artifact = match built {
        Ok(artifact) => artifact,
        Err(error) => {
            lifecycle
                .record_result(RecordVectorTileBuildResultCommand {
                    build_job_id,
                    outcome: VectorTileBuildOutcome::Failed(bounded_failure_reason(&error)),
                    operator_staff_id: config.operator_staff_id,
                })
                .await
                .context("the lakehouse bake failed and its failure could not be recorded")?;
            return Err(error);
        }
    };
    let release_id = artifact.1.release_id;
    lifecycle
        .record_result(RecordVectorTileBuildResultCommand {
            build_job_id,
            outcome: VectorTileBuildOutcome::Validated {
                evidence: artifact.0,
                artifact: artifact.1,
            },
            operator_staff_id: config.operator_staff_id,
        })
        .await?;
    let manifest = PromoteTileLayerStatic::new(uow)
        .execute(PromoteTileLayerStaticCommand {
            unit_key: config.unit_key.clone(),
            build_job_id,
            expected_active_release_id: active.release_id,
            expected_serving_generation: active.serving_generation,
            idempotency_key: config.promote_idempotency_key.clone(),
            operator_staff_id: config.operator_staff_id,
        })
        .await?;
    // Only after the tiles that contain the edits are served may the overlay forget them.
    record_fold(config, summary.edits_through_change_seq, release_id).await?;
    println!(
        "lakehouse-tile-bake-ok unit={} build_job_id={build_job_id} release_id={release_id} manifest_generation={} gold_snapshot={} folded_through_change_seq={}",
        config.unit_key,
        manifest.manifest_generation.value(),
        summary.canonical_iceberg_snapshot_id,
        summary.edits_through_change_seq
    );
    Ok(())
}
