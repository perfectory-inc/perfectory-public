use async_trait::async_trait;
use foundation_outbox::object_storage::FileObjectStorage;

use super::*;

struct TamperingFileStore {
    inner: FileObjectStorage,
}

#[async_trait]
impl ObjectStorageStreamingService for TamperingFileStore {
    async fn put_streaming_object(
        &self,
        request: StreamingPutObjectRequest,
    ) -> Result<(), PublishError> {
        let key = request.key.clone();
        self.inner.put_streaming_object(request).await?;
        self.inner
            .put_streaming_object(StreamingPutObjectRequest {
                key,
                content_type: "application/vnd.pmtiles".to_owned(),
                cache_control: "no-store".to_owned(),
                size_bytes: 8,
                body: ByteStream::from_static(b"tampered"),
                write_mode: ObjectWriteMode::OverwriteAllowed,
                sha256: None,
            })
            .await
    }

    async fn read_object_sha256_and_size_by_rehash(
        &self,
        key: &str,
    ) -> Result<Option<StreamingObjectRehash>, PublishError> {
        self.inner.read_object_sha256_and_size_by_rehash(key).await
    }
}

struct MissingReadbackFileStore {
    inner: FileObjectStorage,
}

#[async_trait]
impl ObjectStorageStreamingService for MissingReadbackFileStore {
    async fn put_streaming_object(
        &self,
        request: StreamingPutObjectRequest,
    ) -> Result<(), PublishError> {
        self.inner.put_streaming_object(request).await
    }

    async fn read_object_sha256_and_size_by_rehash(
        &self,
        _key: &str,
    ) -> Result<Option<StreamingObjectRehash>, PublishError> {
        Ok(None)
    }
}

#[tokio::test]
async fn an_upload_is_create_only_and_exactly_rehashed() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let root = root.path();
    let source = root.join("create-only-source.pmtiles");
    tokio::fs::write(&source, b"verified-pmtiles-bytes").await?;
    let store = FileObjectStorage::new(root.join("create-only-objects"))?;
    let key = "gold/vector-tiles/releases/complex-test.pmtiles";

    let verified = create_only_upload_and_rehash(&store, &store, &source, key).await?;
    ensure!(verified.size_bytes == 22, "local proof source size drifted");
    let second = store
        .put_streaming_object(StreamingPutObjectRequest {
            key: key.to_owned(),
            content_type: "application/vnd.pmtiles".to_owned(),
            cache_control: "public, max-age=31536000, immutable".to_owned(),
            size_bytes: 22,
            body: ByteStream::from_static(b"verified-pmtiles-bytes"),
            write_mode: ObjectWriteMode::CreateOnly,
            sha256: None,
        })
        .await;
    ensure!(
        matches!(second, Err(PublishError::ObjectAlreadyExists { .. })),
        "second create-only write was not rejected"
    );

    // A rejected retry can reconcile only through the exact readback path.
    let reconciled = create_only_upload_and_rehash(&store, &store, &source, key).await?;
    ensure!(
        reconciled == verified,
        "create-only retry did not rehash exactly"
    );
    store
        .put_streaming_object(StreamingPutObjectRequest {
            key: key.to_owned(),
            content_type: "application/vnd.pmtiles".to_owned(),
            cache_control: "no-store".to_owned(),
            size_bytes: 17,
            body: ByteStream::from_static(b"replacement-bytes"),
            write_mode: ObjectWriteMode::OverwriteAllowed,
            sha256: None,
        })
        .await?;
    ensure!(
        store.get_object_bytes(key)? == b"replacement-bytes",
        "bypass control did not overwrite the object"
    );
    Ok(())
}

#[tokio::test]
async fn a_missing_or_mismatched_readback_is_refused() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let root = root.path();
    let source = root.join("readback-source.pmtiles");
    tokio::fs::write(&source, b"different-bytes").await?;
    let missing_inner = FileObjectStorage::new(root.join("missing-readback-objects"))?;
    let missing = MissingReadbackFileStore {
        inner: missing_inner.clone(),
    };
    let missing_gate =
        create_only_upload_and_rehash(&missing_inner, &missing, &source, "missing-candidate").await;
    ensure!(
        missing_gate.as_ref().err().is_some_and(|error| error
            .to_string()
            .contains("disappeared before registration")),
        "missing exact readback did not refuse registration"
    );

    let tampering = TamperingFileStore {
        inner: FileObjectStorage::new(root.join("mismatched-readback-objects"))?,
    };
    let mismatch_gate = create_only_upload_and_rehash(
        &tampering,
        &tampering.inner,
        &source,
        "mismatched-candidate",
    )
    .await;
    ensure!(
        mismatch_gate
            .as_ref()
            .err()
            .is_some_and(|error| error.to_string().contains("readback mismatch")),
        "mismatched exact readback did not refuse registration"
    );
    Ok(())
}
