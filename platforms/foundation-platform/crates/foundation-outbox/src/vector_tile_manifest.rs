//! Writing the active v2 runtime manifest for the tile edge (root ADR-0254).
//!
//! Its one writer is the tile release that promotes a manifest (root ADR-0636 §3, addendum
//! 2026-12-16): [`publish_active_runtime_manifest`] after every release run, under one lock, so the
//! objects always hold the manifest Catalog marks active, never an older one written late.

use catalog_application::ports::CatalogRepository;
use catalog_infrastructure::PgCatalogRepository;
use foundation_contracts::catalog::VectorTileRuntimeManifestResponse;
use foundation_shared_kernel::events::catalog_v1::{
    vector_tile_runtime_manifest_object_key, VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY,
};
use foundation_shared_kernel::ids::VectorTileRuntimeManifestId;
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    errors::PublishError,
    object_storage::{ObjectStorageService, ObjectWriteMode, PutObjectRequest},
};

const MANIFEST_POINTER_CONTENT_TYPE: &str = "application/json";
const MANIFEST_POINTER_CACHE_CONTROL: &str = "no-cache, max-age=0";
/// The immutable copy of one runtime manifest: its id names it, so it never changes.
const RUNTIME_COPY_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";
/// The transaction lock every write of the runtime manifest objects holds: two units released at
/// once write one after the other, each the manifest active when it holds the lock.
const WRITE_LOCK: &str = "catalog.vector_tile_runtime_manifest.objects";

/// The runtime manifest a release wrote for the tile edge.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WrittenRuntimeManifest {
    /// The manifest's id (its immutable copy's name).
    pub manifest_id: Uuid,
    /// Its generation in Catalog.
    pub manifest_generation: u64,
    /// The SHA-256 of the bytes written.
    pub sha256: String,
}

/// Writes the manifest Catalog marks active to `storage` (root ADR-0254 §1).
///
/// It holds [`WRITE_LOCK`] from before it reads the manifest until both objects are written.
/// `None` when no manifest is active yet. A run again writes the same bytes, so a release that
/// failed after its promotion and before this write repairs the objects when it runs again.
///
/// # Errors
///
/// Returns `PublishError` when Catalog cannot be read or locked, or an object cannot be written.
pub async fn publish_active_runtime_manifest(
    pool: &PgPool,
    storage: &dyn ObjectStorageService,
) -> Result<Option<WrittenRuntimeManifest>, PublishError> {
    let infrastructure = |error: sqlx::Error| PublishError::Infrastructure(error.to_string());
    let mut lock = pool.begin().await.map_err(infrastructure)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(WRITE_LOCK)
        .execute(&mut *lock)
        .await
        .map_err(infrastructure)?;
    let active = PgCatalogRepository::new(pool.clone())
        .get_active_vector_tile_runtime_manifest()
        .await
        .map_err(|error| PublishError::Infrastructure(error.to_string()))?
        .map(VectorTileRuntimeManifestResponse::from);
    let Some(manifest) = active else {
        lock.rollback().await.map_err(infrastructure)?;
        return Ok(None);
    };
    let sha256 = write_runtime_manifest(storage, &manifest).await?;
    lock.commit().await.map_err(infrastructure)?;
    Ok(Some(WrittenRuntimeManifest {
        manifest_id: manifest.current_version,
        manifest_generation: manifest.manifest_generation,
        sha256,
    }))
}

/// Writes `manifest` for the tile edge (root ADR-0254 §1): create-only under its id
/// (`vector_tile_runtime_manifest_object_key`), then the pointer the edge serves. Returns the bytes'
/// SHA-256.
///
/// # Errors
///
/// Returns `PublishError` when the manifest cannot be encoded or an object cannot be written.
pub async fn write_runtime_manifest(
    storage: &dyn ObjectStorageService,
    manifest: &VectorTileRuntimeManifestResponse,
) -> Result<String, PublishError> {
    let body = serde_json::to_vec(manifest)
        .map_err(|error| PublishError::Broadcaster(error.to_string()))?;
    let sha256 = format!("{:x}", Sha256::digest(&body));
    let copy = PutObjectRequest {
        key: vector_tile_runtime_manifest_object_key(VectorTileRuntimeManifestId::new(
            manifest.current_version,
        )),
        body: body.clone(),
        content_type: MANIFEST_POINTER_CONTENT_TYPE.to_owned(),
        cache_control: RUNTIME_COPY_CACHE_CONTROL.to_owned(),
        write_mode: ObjectWriteMode::CreateOnly,
        sha256: Some(sha256.clone()),
    };
    match storage.put_object(copy).await {
        // Written before: the copy is derived from the immutable manifest row, so it is the same.
        Ok(()) | Err(PublishError::ObjectAlreadyExists { .. }) => {}
        Err(error) => return Err(error),
    }
    storage
        .put_object(PutObjectRequest {
            key: VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY.to_owned(),
            body,
            content_type: MANIFEST_POINTER_CONTENT_TYPE.to_owned(),
            cache_control: MANIFEST_POINTER_CACHE_CONTROL.to_owned(),
            // The pointer moves with every publication.
            write_mode: ObjectWriteMode::OverwriteAllowed,
            sha256: Some(sha256.clone()),
        })
        .await?;
    Ok(sha256)
}
