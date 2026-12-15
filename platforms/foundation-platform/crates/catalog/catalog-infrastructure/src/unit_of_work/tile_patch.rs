//! Root ADR-0650: a patched tile unit's patch publications are append-only Catalog facts, and the
//! runtime manifest selects one per base release the way it selects the release. The lakehouse
//! patch publisher records one and selects it here; the manifest read derives the client's tile URL
//! (`…/<unit>-<release>/p<N>/{z}/{x}/{y}`) from the selection.

use super::{
    insert_outbox_event, load_vector_tile_runtime_manifest_by_id, lock_runtime_manifest_pointer_tx,
    map_runtime_manifest_gate_error, map_sqlx, runtime_manifest_published_event, CatalogError,
    PgPool, Row, Uuid, VectorTileReleaseId, VectorTileRuntimeManifestId,
};

/// The cumulative patch archive `<unit>-<release>.patch-<generation>.pmtiles` a publication serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TilePatchArchive {
    /// The `<N>` of the archive's key and of the tile URL's `p<N>` segment.
    pub generation: u64,
    /// Lowercase SHA-256 of the uploaded archive, rehashed after the create-only upload.
    pub sha256: String,
    /// The archive's size in bytes.
    pub bytes: u64,
    /// Tiles the archive holds, tombstones included.
    pub tiles: u64,
    /// Tombstones: tiles a patch empties where a dirty tile lost every feature.
    pub empty_tiles: u64,
}

/// One row of `catalog.vector_tile_patch`: what the base plus its patch serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TilePatchPublication {
    /// Moves on every publication over the base, a new archive or a snapshot with no tile change.
    pub generation: u64,
    /// The Gold snapshot the base plus this patch serves.
    pub gold_snapshot: String,
    /// The map-edit change sequence this publication's tiles fold.
    pub folded_through_change_seq: u64,
    /// The archive served over the base, or none yet.
    pub patch: Option<TilePatchArchive>,
}

fn unsigned(row: &sqlx::postgres::PgRow, name: &str) -> Result<u64, CatalogError> {
    u64::try_from(row.try_get::<i64, _>(name).map_err(map_sqlx)?)
        .map_err(|error| CatalogError::Infrastructure(format!("{name}: {error}")))
}

/// The publication the active runtime manifest selects over `release`, if any.
///
/// # Errors
/// Returns a [`CatalogError`] when the read fails or a stored count is negative.
pub async fn served_tile_patch(
    executor: impl sqlx::PgExecutor<'_>,
    release: VectorTileReleaseId,
) -> Result<Option<TilePatchPublication>, CatalogError> {
    let row = sqlx::query(
        "SELECT patch.publication_generation, patch.gold_snapshot, patch.folded_through_change_seq,
                patch.patch_generation, patch.patch_sha256, patch.patch_bytes, patch.patch_tiles,
                patch.patch_empty_tiles
           FROM catalog.vector_tile_runtime_manifest_pointer AS pointer
           JOIN catalog.vector_tile_runtime_manifest_unit AS selected
             ON selected.manifest_id = pointer.manifest_id
           JOIN catalog.vector_tile_patch AS patch
             ON patch.release_id = selected.release_id
            AND patch.publication_generation = selected.patch_publication_generation
          WHERE pointer.singleton AND selected.release_id = $1",
    )
    .bind(release.as_uuid())
    .fetch_optional(executor)
    .await
    .map_err(map_sqlx)?;
    let Some(row) = row else { return Ok(None) };
    let patch = if row
        .try_get::<Option<i64>, _>("patch_generation")
        .map_err(map_sqlx)?
        .is_some()
    {
        Some(TilePatchArchive {
            generation: unsigned(&row, "patch_generation")?,
            sha256: row.try_get("patch_sha256").map_err(map_sqlx)?,
            bytes: unsigned(&row, "patch_bytes")?,
            tiles: unsigned(&row, "patch_tiles")?,
            empty_tiles: unsigned(&row, "patch_empty_tiles")?,
        })
    } else {
        None
    };
    Ok(Some(TilePatchPublication {
        generation: unsigned(&row, "publication_generation")?,
        gold_snapshot: row.try_get("gold_snapshot").map_err(map_sqlx)?,
        folded_through_change_seq: unsigned(&row, "folded_through_change_seq")?,
        patch,
    }))
}

/// The generation past every publication over `release`, served or not: a rollback selects an
/// earlier one and the later rows stay facts.
///
/// # Errors
/// Returns a [`CatalogError`] when the read fails.
pub async fn next_tile_patch_generation(
    pool: &PgPool,
    release: VectorTileReleaseId,
) -> Result<u64, CatalogError> {
    let last: i64 = sqlx::query_scalar(
        "SELECT coalesce(max(publication_generation), 0) FROM catalog.vector_tile_patch
          WHERE release_id = $1",
    )
    .bind(release.as_uuid())
    .fetch_one(pool)
    .await
    .map_err(map_sqlx)?;
    u64::try_from(last)
        .map(|last| last + 1)
        .map_err(|error| CatalogError::Infrastructure(error.to_string()))
}

/// Records `publication` over `release` and selects it in a new runtime manifest that carries every
/// other unit's selection, in one transaction, through the compare-and-swap gate every publication
/// passes. `expected` is the publication generation served when the caller read it; the publish is
/// refused when the release is no longer served or another publication was selected since.
/// Returns the promoted manifest generation.
///
/// # Errors
/// Returns [`CatalogError::InvalidVectorTileRuntimeManifest`] for a moved selection or a gate refusal,
/// and a [`CatalogError`] for a row the schema refuses.
pub async fn publish_tile_patch(
    pool: &PgPool,
    release: VectorTileReleaseId,
    expected: Option<u64>,
    publication: &TilePatchPublication,
) -> Result<u64, CatalogError> {
    let moved = |message: String| CatalogError::InvalidVectorTileRuntimeManifest(message);
    let signed = |value: u64| {
        i64::try_from(value).map_err(|_| {
            CatalogError::Infrastructure(format!("tile patch value {value} overflows BIGINT"))
        })
    };
    let mut tx = pool.begin().await.map_err(map_sqlx)?;
    let current = lock_runtime_manifest_pointer_tx(&mut tx)
        .await?
        .ok_or_else(|| moved("no runtime manifest is active".to_owned()))?;
    let selected: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM catalog.vector_tile_runtime_manifest_unit
                         WHERE manifest_id = $1 AND release_id = $2)",
    )
    .bind(current)
    .bind(release.as_uuid())
    .fetch_one(&mut *tx)
    .await
    .map_err(map_sqlx)?;
    if !selected {
        return Err(moved(format!("base release {release} is no longer served")));
    }
    let served = served_tile_patch(&mut *tx, release).await?;
    if served.as_ref().map(|served| served.generation) != expected {
        return Err(moved(format!(
            "the tile patch publication over {release} moved since it was read"
        )));
    }
    let archive = publication.patch.as_ref();
    sqlx::query(
        "INSERT INTO catalog.vector_tile_patch
            (release_id, publication_generation, gold_snapshot, folded_through_change_seq,
             patch_generation, patch_sha256, patch_bytes, patch_tiles, patch_empty_tiles)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(release.as_uuid())
    .bind(signed(publication.generation)?)
    .bind(&publication.gold_snapshot)
    .bind(signed(publication.folded_through_change_seq)?)
    .bind(
        archive
            .map(|archive| signed(archive.generation))
            .transpose()?,
    )
    .bind(archive.map(|archive| archive.sha256.clone()))
    .bind(archive.map(|archive| signed(archive.bytes)).transpose()?)
    .bind(archive.map(|archive| signed(archive.tiles)).transpose()?)
    .bind(
        archive
            .map(|archive| signed(archive.empty_tiles))
            .transpose()?,
    )
    .execute(&mut *tx)
    .await
    .map_err(map_sqlx)?;
    let manifest_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO catalog.vector_tile_runtime_manifest (id, manifest_generation, published_at)
         SELECT $1, coalesce(max(manifest_generation), 0) + 1, now()
           FROM catalog.vector_tile_runtime_manifest",
    )
    .bind(manifest_id)
    .execute(&mut *tx)
    .await
    .map_err(map_sqlx)?;
    // Every unit keeps its selection; the one serving this base now names the new publication.
    sqlx::query(
        "INSERT INTO catalog.vector_tile_runtime_manifest_unit
            (manifest_id, publication_unit_id, release_id, serving_generation, data_revision,
             canonical_iceberg_snapshot_id, patch_publication_generation)
         SELECT $2, publication_unit_id, release_id, serving_generation, data_revision,
                canonical_iceberg_snapshot_id,
                CASE WHEN release_id = $3 THEN $4 ELSE patch_publication_generation END
           FROM catalog.vector_tile_runtime_manifest_unit
          WHERE manifest_id = $1",
    )
    .bind(current)
    .bind(manifest_id)
    .bind(release.as_uuid())
    .bind(signed(publication.generation)?)
    .execute(&mut *tx)
    .await
    .map_err(map_sqlx)?;
    let promoted: i64 =
        sqlx::query_scalar("SELECT catalog.promote_vector_tile_runtime_manifest($1, $2)")
            .bind(current)
            .bind(manifest_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(map_runtime_manifest_gate_error)?;
    // The same public event every promotion writes (root ADR-0254), so the edge's copy follows.
    let manifest = load_vector_tile_runtime_manifest_by_id(
        &mut tx,
        VectorTileRuntimeManifestId::new(manifest_id),
    )
    .await?
    .ok_or_else(|| moved("the promotion gate left no runtime manifest under its id".to_owned()))?;
    insert_outbox_event(&mut tx, &runtime_manifest_published_event(&manifest)).await?;
    tx.commit().await.map_err(map_sqlx)?;
    u64::try_from(promoted).map_err(|error| CatalogError::Infrastructure(error.to_string()))
}
