//! A `PMTiles` archive stored once under its key and read back whole before anything names it.

use std::{path::Path, process::Output};

use anyhow::{bail, ensure, Context as _};
use foundation_outbox::errors::PublishError;
use foundation_outbox::object_storage::{
    ByteStream, ObjectStorageStreamingService, ObjectWriteMode, StreamingObjectRehash,
    StreamingPutObjectRequest,
};
use sha2::{Digest as _, Sha256};
use tokio::io::AsyncReadExt as _;

pub async fn create_only_upload_and_rehash(
    writer: &dyn ObjectStorageStreamingService,
    reader: &dyn ObjectStorageStreamingService,
    path: &Path,
    key: &str,
) -> anyhow::Result<StreamingObjectRehash> {
    let local = hash_file(path).await?;
    let body = ByteStream::from_path(path)
        .await
        .with_context(|| format!("failed to open PMTiles stream {}", path.display()))?;
    let upload = writer
        .put_streaming_object(StreamingPutObjectRequest {
            key: key.to_owned(),
            content_type: "application/vnd.pmtiles".to_owned(),
            cache_control: "public, max-age=31536000, immutable".to_owned(),
            size_bytes: local.size_bytes,
            body,
            write_mode: ObjectWriteMode::CreateOnly,
            sha256: None,
        })
        .await;
    match upload {
        Ok(()) => {}
        Err(PublishError::ObjectAlreadyExists { key: collided }) if collided == key => {
            // A retry still performs the create-only request; storage rejects the second write.
            // Only a full GET rehash equal to this attempt's local archive may reconcile it.
        }
        Err(error) => {
            return Err(anyhow::Error::new(error))
                .with_context(|| format!("create-only PMTiles upload failed for {key}"));
        }
    }
    let readback = reader
        .read_object_sha256_and_size_by_rehash(key)
        .await
        .with_context(|| format!("exact GET rehash failed for uploaded PMTiles {key}"))?
        .with_context(|| format!("uploaded PMTiles {key} disappeared before registration"))?;
    ensure!(
        readback.checksum_sha256 == local.checksum_sha256
            && readback.size_bytes == local.size_bytes,
        "uploaded PMTiles readback mismatch: local sha256={} bytes={}, stored sha256={} bytes={}",
        local.checksum_sha256,
        local.size_bytes,
        readback.checksum_sha256,
        readback.size_bytes
    );
    Ok(readback)
}

async fn hash_file(path: &Path) -> anyhow::Result<StreamingObjectRehash> {
    let mut file = tokio::fs::File::open(path)
        .await
        .with_context(|| format!("failed to open {} for SHA-256", path.display()))?;
    let mut hasher = Sha256::new();
    let mut size_bytes = 0_u64;
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size_bytes = size_bytes
            .checked_add(u64::try_from(read)?)
            .context("PMTiles byte count overflowed u64")?;
    }
    ensure!(size_bytes > 0, "PMTiles archive is empty");
    Ok(StreamingObjectRehash {
        checksum_sha256: format!("{:x}", hasher.finalize()),
        size_bytes,
        observed_e_tag: None,
        observed_last_modified: None,
    })
}

pub fn ensure_tool_success(tool: &str, output: &Output) -> anyhow::Result<()> {
    if output.status.success() {
        return Ok(());
    }
    bail!(
        "{tool} failed with status {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )
}

pub fn bounded_failure_reason(error: &anyhow::Error) -> String {
    error.to_string().chars().take(2_000).collect::<String>()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use async_trait::async_trait;
    use foundation_outbox::object_storage::FileObjectStorage;
    use uuid::Uuid;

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

    async fn prove_file_store_create_only_and_bypass(root: &Path) -> anyhow::Result<()> {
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

    async fn prove_missing_and_mismatched_readback_are_refused(root: &Path) -> anyhow::Result<()> {
        let source = root.join("readback-source.pmtiles");
        tokio::fs::write(&source, b"different-bytes").await?;
        let missing_inner = FileObjectStorage::new(root.join("missing-readback-objects"))?;
        let missing = MissingReadbackFileStore {
            inner: missing_inner.clone(),
        };
        let missing_gate =
            create_only_upload_and_rehash(&missing_inner, &missing, &source, "missing-candidate")
                .await;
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

    fn temp_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("perfectory-{label}-{}", Uuid::new_v4()))
    }

    #[tokio::test]
    async fn file_store_upload_is_create_only_and_exactly_rehashed() -> anyhow::Result<()> {
        let root = temp_root("static-create-only");
        tokio::fs::create_dir_all(&root).await?;
        prove_file_store_create_only_and_bypass(&root).await?;
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[tokio::test]
    async fn mismatched_exact_readback_is_refused_before_registration() -> anyhow::Result<()> {
        let root = temp_root("static-readback-mismatch");
        tokio::fs::create_dir_all(&root).await?;
        prove_missing_and_mismatched_readback_are_refused(&root).await?;
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }
}
