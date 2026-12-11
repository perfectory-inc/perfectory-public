//! Writing the active v2 runtime manifest for the tile edge (root ADR-0254).

use std::sync::Arc;

use async_trait::async_trait;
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
    broadcaster::{EventBroadcaster, EventEnvelope},
    errors::PublishError,
    object_storage::{ObjectStorageService, ObjectWriteMode, PutObjectRequest},
};

const MANIFEST_POINTER_CONTENT_TYPE: &str = "application/json";
const MANIFEST_POINTER_CACHE_CONTROL: &str = "no-cache, max-age=0";
/// Root ADR-0254: a complete v2 runtime manifest became the active one.
const RUNTIME_PUBLISHED_EVENT_TYPE: &str = "catalog.vector_tile_runtime_manifest.published.v2";
/// The immutable copy of one runtime manifest: its id names it, so it never changes.
const RUNTIME_COPY_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";
/// The events whose delivery writes objects (the runtime manifest).
///
/// A publisher with no object storage leaves them pending, visible, rather than deliver them without their
/// effect (root ADR-0636 §2).
pub const OBJECT_WRITING_EVENT_TYPES: [&str; 1] = [RUNTIME_PUBLISHED_EVENT_TYPE];

#[derive(Clone)]
#[allow(clippy::module_name_repetitions)]
/// Postgres-backed reader of the active runtime manifest.
pub struct PgVectorTileManifestReader {
    pool: PgPool,
}

impl PgVectorTileManifestReader {
    /// Creates a Postgres-backed manifest reader.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
/// Reads the v2 runtime manifest Catalog marks active, in the shape the API serves (root ADR-0254).
pub trait RuntimeManifestReader: Send + Sync {
    /// Returns the active v2 runtime manifest, or `None` when none was published.
    ///
    /// # Errors
    ///
    /// Returns `PublishError` when Catalog storage cannot be read.
    async fn get_active_runtime_manifest(
        &self,
    ) -> Result<Option<VectorTileRuntimeManifestResponse>, PublishError>;
}

#[async_trait]
impl RuntimeManifestReader for PgVectorTileManifestReader {
    async fn get_active_runtime_manifest(
        &self,
    ) -> Result<Option<VectorTileRuntimeManifestResponse>, PublishError> {
        let manifest = PgCatalogRepository::new(self.pool.clone())
            .get_active_vector_tile_runtime_manifest()
            .await
            .map_err(|error| PublishError::Infrastructure(error.to_string()))?;
        Ok(manifest.map(VectorTileRuntimeManifestResponse::from))
    }
}

#[derive(Clone)]
#[allow(clippy::module_name_repetitions)]
/// Catalog event broadcaster that writes each active v2 runtime manifest to the tile edge's bucket.
pub struct CatalogEventBroadcaster {
    reader: Arc<dyn RuntimeManifestReader>,
    storage: Arc<dyn ObjectStorageService>,
    fallback: Arc<dyn EventBroadcaster>,
}

impl CatalogEventBroadcaster {
    /// Root ADR-0254: on every runtime manifest publication, write the active v2 manifest to
    /// `storage` — create-only under its id (`vector_tile_runtime_manifest_object_key`) and as the
    /// pointer the tile edge serves — before the event goes on to `fallback`. Other events go
    /// straight to `fallback`.
    #[must_use]
    pub fn new(
        reader: Arc<dyn RuntimeManifestReader>,
        storage: Arc<dyn ObjectStorageService>,
        fallback: Arc<dyn EventBroadcaster>,
    ) -> Self {
        Self {
            reader,
            storage,
            fallback,
        }
    }

    async fn publish_runtime_manifest(&self, event: &EventEnvelope) -> Result<(), PublishError> {
        let event_manifest_id = event_manifest_id(event)?;
        let active = self
            .reader
            .get_active_runtime_manifest()
            .await?
            .ok_or_else(|| {
                PublishError::Infrastructure(
                    "no active v2 runtime manifest while writing its published event".to_owned(),
                )
            })?;
        if active.current_version != event_manifest_id {
            // A later publication is active; its own event writes it. Nothing older replaces it.
            tracing::warn!(
                event_id = %event.event_id,
                event_manifest_id = %event_manifest_id,
                active_manifest_id = %active.current_version,
                "skipping a superseded runtime manifest publication"
            );
            return self.fallback.publish(event).await;
        }
        let body = serde_json::to_vec(&active)
            .map_err(|error| PublishError::Broadcaster(error.to_string()))?;
        let sha256 = format!("{:x}", Sha256::digest(&body));
        let copy = PutObjectRequest {
            key: vector_tile_runtime_manifest_object_key(VectorTileRuntimeManifestId::new(
                event_manifest_id,
            )),
            body: body.clone(),
            content_type: MANIFEST_POINTER_CONTENT_TYPE.to_owned(),
            cache_control: RUNTIME_COPY_CACHE_CONTROL.to_owned(),
            write_mode: ObjectWriteMode::CreateOnly,
            sha256: Some(sha256.clone()),
        };
        match self.storage.put_object(copy).await {
            // A retried event: the copy is derived from the immutable manifest row, so it is the same.
            Ok(()) | Err(PublishError::ObjectAlreadyExists { .. }) => {}
            Err(error) => return Err(error),
        }
        self.storage
            .put_object(PutObjectRequest {
                key: VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY.to_owned(),
                body,
                content_type: MANIFEST_POINTER_CONTENT_TYPE.to_owned(),
                cache_control: MANIFEST_POINTER_CACHE_CONTROL.to_owned(),
                // The pointer moves with every publication.
                write_mode: ObjectWriteMode::OverwriteAllowed,
                sha256: Some(sha256),
            })
            .await?;
        self.fallback.publish(event).await
    }
}

#[async_trait]
impl EventBroadcaster for CatalogEventBroadcaster {
    async fn publish(&self, event: &EventEnvelope) -> Result<(), PublishError> {
        if event.event_type == RUNTIME_PUBLISHED_EVENT_TYPE {
            self.publish_runtime_manifest(event).await
        } else {
            self.fallback.publish(event).await
        }
    }
}

fn event_manifest_id(event: &EventEnvelope) -> Result<Uuid, PublishError> {
    let raw_manifest_id = event
        .payload
        .get("manifest_id")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| {
            PublishError::Broadcaster(format!(
                "{} payload is missing manifest_id",
                event.event_type
            ))
        })?;
    Uuid::parse_str(raw_manifest_id).map_err(|error| {
        PublishError::Broadcaster(format!(
            "{} payload has invalid manifest_id {raw_manifest_id}: {error}",
            event.event_type
        ))
    })
}
