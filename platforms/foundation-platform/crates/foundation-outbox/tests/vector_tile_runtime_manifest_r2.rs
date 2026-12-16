//! Root ADR-0254: the active v2 runtime manifest is written to the tile edge's bucket, once under its
//! id and as the pointer the edge serves.

use std::{collections::BTreeMap, error::Error, sync::Arc};

use async_trait::async_trait;
use chrono::Utc;
use foundation_contracts::catalog::VectorTileRuntimeManifestResponse;
use foundation_outbox::{
    object_storage::{ObjectStorageService, ObjectWriteMode, PutObjectRequest},
    vector_tile_manifest::write_runtime_manifest,
    PublishError,
};
use foundation_shared_kernel::events::catalog_v1::{
    vector_tile_runtime_manifest_object_key, VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY,
};
use foundation_shared_kernel::ids::VectorTileRuntimeManifestId;
use tokio::sync::Mutex;
use uuid::Uuid;

type TestResult<T = ()> = Result<T, Box<dyn Error + Send + Sync>>;

/// Records every write; answers "already exists" for the keys in `existing`.
#[derive(Clone, Default)]
struct RecordingStorage {
    requests: Arc<Mutex<Vec<PutObjectRequest>>>,
    existing: Vec<String>,
}

#[async_trait]
impl ObjectStorageService for RecordingStorage {
    async fn put_object(&self, request: PutObjectRequest) -> Result<(), PublishError> {
        let exists = self.existing.contains(&request.key)
            && matches!(request.write_mode, ObjectWriteMode::CreateOnly);
        let key = request.key.clone();
        self.requests.lock().await.push(request);
        if exists {
            return Err(PublishError::ObjectAlreadyExists { key });
        }
        Ok(())
    }

    async fn read_object_sha256(&self, _key: &str) -> Result<Option<String>, PublishError> {
        Ok(None)
    }
}

fn manifest(id: Uuid) -> VectorTileRuntimeManifestResponse {
    VectorTileRuntimeManifestResponse {
        schema_version: 2,
        current_version: id,
        manifest_generation: 14,
        refresh_after_seconds: 4,
        published_at: Utc::now(),
        publication_units: BTreeMap::new(),
    }
}

#[tokio::test]
async fn the_active_manifest_is_written_once_under_its_id_and_as_the_pointer() -> TestResult {
    let id = Uuid::now_v7();
    let active = manifest(id);
    let storage = RecordingStorage::default();
    let sha256 = write_runtime_manifest(&storage, &active).await?;

    let requests = std::mem::take(&mut *storage.requests.lock().await);
    let [copy, pointer] = requests.as_slice() else {
        return Err(format!("expected two writes, got {}", requests.len()).into());
    };
    assert_eq!(
        copy.key,
        vector_tile_runtime_manifest_object_key(VectorTileRuntimeManifestId::new(id))
    );
    assert!(matches!(copy.write_mode, ObjectWriteMode::CreateOnly));
    assert_eq!(copy.cache_control, "public, max-age=31536000, immutable");
    assert_eq!(pointer.key, VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY);
    assert!(matches!(
        pointer.write_mode,
        ObjectWriteMode::OverwriteAllowed
    ));
    assert_eq!(pointer.cache_control, "no-cache, max-age=0");
    // The bytes are the API's: the same response type, serialized once.
    assert_eq!(copy.body, serde_json::to_vec(&active)?);
    assert_eq!(pointer.body, copy.body);
    assert_eq!(pointer.sha256, copy.sha256);
    assert_eq!(pointer.sha256.as_deref(), Some(sha256.as_str()));
    Ok(())
}

#[tokio::test]
async fn a_run_again_still_moves_the_pointer_when_the_copy_exists() -> TestResult {
    let id = Uuid::now_v7();
    let storage = RecordingStorage {
        existing: vec![vector_tile_runtime_manifest_object_key(
            VectorTileRuntimeManifestId::new(id),
        )],
        ..RecordingStorage::default()
    };
    write_runtime_manifest(&storage, &manifest(id)).await?;
    let keys: Vec<String> = storage
        .requests
        .lock()
        .await
        .iter()
        .map(|request| request.key.clone())
        .collect();
    assert_eq!(
        keys.last().map(String::as_str),
        Some(VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY)
    );
    Ok(())
}
