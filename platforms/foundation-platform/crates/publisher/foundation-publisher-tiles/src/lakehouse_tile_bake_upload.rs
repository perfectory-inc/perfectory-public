//! The gates of a merged archive, and its publication as the unit's release.

use super::*;
use foundation_outbox::object_storage::{
    create_only_copy_and_rehash, CreateOnlyCopyObjectRequest, StreamingObjectRehash,
    SINGLE_COPY_MAX_BYTES,
};

/// What the bake produced before anything is written: the archive, the maxzoom id gate (the SHA-256
/// of its id hashes and the sub-pixel ids it allowed to be missing), and — when the active release came from another oven — the first-release equivalence
/// outcome with the file its whole evidence was written to.
pub(super) struct Gated {
    pub(super) archive: PathBuf,
    pub(super) ids: IdGate,
    pub(super) equivalence: Option<(tile_equivalence::Equivalence, PathBuf)>,
}

/// How the gate names the served ids the maxzoom tiles miss: from what each prefix's own gate found.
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

/// The active release a bake compares against, unless it is itself a lakehouse bake.
pub(super) fn compared_with(active: &ActiveStatic) -> Option<&str> {
    tile_equivalence::skipped(active.origin)
        .is_none()
        .then_some(active.pmtiles_object_key.as_str())
}

/// Copies the merged archive `stored` (its key in the tile derivatives bucket and its bytes' rehash)
/// create-only to the build's release key and rehashes it, and digests the evidence the build result
/// records: the maxzoom id gate and the first-release equivalence verdict. The copy is server-side, so
/// publishing sends no byte out of the task (2026-12-10: re-uploading the archive it had just
/// downloaded was 8.8 GB of internet egress a national parcel bake).
pub(super) async fn upload_gated(
    config: &Config,
    build_job_id: VectorTileBuildJobId,
    (key, rehash): (&str, &StreamingObjectRehash),
    id_gate: &IdGate,
    equivalence: Value,
    served: &ServedSummary,
) -> anyhow::Result<(BuildEvidenceDigest, ValidatedPmtilesArtifact)> {
    let storage = TileDerivativeR2Config::from_env()?;
    let release_id = static_release_id_for_build(build_job_id);
    let object_key = storage.release_key(&config.unit_key, &release_id.to_string())?;
    ensure!(
        object_key == static_release_pmtiles_object_key(&config.unit_key, release_id),
        "the storage prefix does not produce the release-addressed key"
    );
    let reader = R2ObjectStorage::from_config(storage.reader_config());
    let writer = R2ObjectStorage::from_config(storage.writer);
    let verified = create_only_copy_and_rehash(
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
    .with_context(|| format!("create-only PMTiles copy of {key} to {object_key} failed"))?;
    let source_id = static_release_martin_source_id(&config.unit_key, release_id);
    let evidence = serde_json::to_vec(&serde_json::json!({
        "schema_version": 2,
        "kind": "lakehouse_bake",
        "build_job_id": build_job_id.to_string(),
        "release_id": release_id.to_string(),
        "gold_snapshot": served.canonical_iceberg_snapshot_id,
        "source_snapshot_id": served.source_snapshot_id,
        "served_summary_schema": served.schema_version,
        "edits_through_change_seq": served.edits_through_change_seq,
        "served_row_count": served.served_row_count,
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
            file_asset_id: static_file_asset_id_for_build(build_job_id),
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
/// what the release runs.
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
            // The parcels bake binds the Silver snapshot it read. The matching
            // verdict that once had to pass first is shelved.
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
                    outcome: VectorTileBuildOutcome::Failed(
                        error.to_string().chars().take(2_000).collect(),
                    ),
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
