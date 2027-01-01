//! Object storage adapter that writes provider-relative keys under a local filesystem root.

use std::{
    fs::{self, OpenOptions},
    io::Write as _,
    path::{Path, PathBuf},
};

use async_trait::async_trait;
use foundation_shared_kernel::Sha256Hex;
use tokio::io::{self, AsyncReadExt as _, AsyncWriteExt as _};

use crate::errors::PublishError;

use super::{
    copy::{copy_plan, CopyPlan},
    CreateOnlyCopyObjectRequest, EvidenceByteReader, ObjectStorageService,
    ObjectStorageStreamingService, ObjectWriteMode, PutObjectRequest, StreamingObjectRehash,
    StreamingPutObjectRequest,
};

#[derive(Clone, Debug)]
#[allow(clippy::module_name_repetitions)]
/// Object storage adapter that writes provider-relative keys under a local filesystem root.
pub struct FileObjectStorage {
    root: PathBuf,
}

impl FileObjectStorage {
    /// Creates a local filesystem object storage adapter rooted at `root`.
    ///
    /// # Errors
    ///
    /// Returns `PublishError` when the root directory cannot be created.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, PublishError> {
        let root = root.as_ref();
        fs::create_dir_all(root).map_err(|error| {
            PublishError::Infrastructure(format!(
                "failed to create file object storage root {}: {error}",
                root.display()
            ))
        })?;
        Ok(Self {
            root: root.to_path_buf(),
        })
    }

    /// Reads bytes back from a previously written provider-relative key.
    ///
    /// # Errors
    ///
    /// Returns `PublishError` when the key is invalid or the file cannot be read.
    pub fn get_object_bytes(&self, key: &str) -> Result<Vec<u8>, PublishError> {
        let path = self.resolve_key_path(key)?;
        fs::read(&path).map_err(|error| {
            PublishError::Infrastructure(format!(
                "failed to read local object {}: {error}",
                path.display()
            ))
        })
    }

    fn resolve_key_path(&self, key: &str) -> Result<PathBuf, PublishError> {
        validate_file_object_key(key)?;
        Ok(self
            .root
            .join(key.replace('/', std::path::MAIN_SEPARATOR_STR)))
    }
}

#[async_trait]
impl ObjectStorageService for FileObjectStorage {
    async fn put_object(&self, request: PutObjectRequest) -> Result<(), PublishError> {
        let path = self.resolve_key_path(&request.key)?;
        let parent = path.parent().ok_or_else(|| {
            PublishError::Infrastructure(format!(
                "local object key {} did not resolve to a file path",
                request.key
            ))
        })?;
        fs::create_dir_all(parent).map_err(|error| {
            PublishError::Infrastructure(format!(
                "failed to create local object parent {}: {error}",
                parent.display()
            ))
        })?;
        match request.write_mode {
            // CreateOnly => local parity with R2 conditional write: `create_new(true)`
            // fails with `AlreadyExists` if the key is already present, which maps to
            // ObjectAlreadyExists for the caller's write-once reconcile.
            ObjectWriteMode::CreateOnly => {
                let mut file = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&path)
                    .map_err(|error| map_file_create_only_error(&request.key, &path, &error))?;
                file.write_all(&request.body).map_err(|error| {
                    PublishError::Infrastructure(format!(
                        "failed to write local object {}: {error}",
                        path.display()
                    ))
                })?;
            }
            // OverwriteAllowed => current unconditional overwrite behaviour.
            ObjectWriteMode::OverwriteAllowed => {
                fs::write(&path, request.body).map_err(|error| {
                    PublishError::Infrastructure(format!(
                        "failed to write local object {}: {error}",
                        path.display()
                    ))
                })?;
            }
        }
        // `request.sha256` is intentionally not persisted as side-car metadata locally: the local
        // adapter's `read_object_sha256` rehashes the stored bytes (cheap on the filesystem), so it
        // stays consistent with whatever was actually written, with no extra file to keep in sync.
        Ok(())
    }

    async fn read_object_sha256(&self, key: &str) -> Result<Option<String>, PublishError> {
        let path = self.resolve_key_path(key)?;
        match fs::read(&path) {
            // Cheap locally: rehash the existing bytes rather than storing side-car metadata.
            Ok(bytes) => Ok(Some(String::from(Sha256Hex::of(&bytes)))),
            // No object at the key => no checksum to report (mirrors R2 returning no metadata).
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(PublishError::Infrastructure(format!(
                "failed to read local object for checksum {}: {error}",
                path.display()
            ))),
        }
    }

    async fn read_object_bytes(&self, key: &str) -> Result<Vec<u8>, PublishError> {
        self.get_object_bytes(key)
    }

    async fn list_keys_after(
        &self,
        prefix: &str,
        after: &str,
    ) -> Result<Vec<String>, PublishError> {
        let mut keys = Vec::new();
        let mut folders = vec![self.root.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).map_err(|error| list_error(&folder, &error))? {
                let path = entry.map_err(|error| list_error(&folder, &error))?.path();
                if path.is_dir() {
                    folders.push(path);
                } else if let Ok(relative) = path.strip_prefix(&self.root) {
                    let key = relative.to_string_lossy();
                    keys.push(key.replace(std::path::MAIN_SEPARATOR, "/"));
                }
            }
        }
        keys.retain(|key| key.starts_with(prefix) && key.as_str() > after);
        keys.sort_unstable();
        Ok(keys)
    }
}

#[async_trait]
impl EvidenceByteReader for FileObjectStorage {
    /// Reads the stored bytes back so a `CreateOnly` collision can be reconciled locally the same
    /// way it is against R2: by comparing exact bytes, never by trusting the key alone.
    async fn read_evidence_bytes(&self, key: &str) -> Result<Vec<u8>, PublishError> {
        self.get_object_bytes(key)
    }
}

#[async_trait]
impl ObjectStorageStreamingService for FileObjectStorage {
    async fn copy_object_create_only(
        &self,
        request: CreateOnlyCopyObjectRequest,
    ) -> Result<(), PublishError> {
        let plan = copy_plan(&request)?;
        let source_path = self.resolve_key_path(&request.source_key)?;
        let destination_path = self.resolve_key_path(&request.destination_key)?;
        // Refuse retries before touching the source; reconciliation reads the existing destination.
        match tokio::fs::metadata(&destination_path).await {
            Ok(_) => {
                return Err(PublishError::ObjectAlreadyExists {
                    key: request.destination_key,
                })
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(PublishError::Infrastructure(format!(
                    "failed to stat copy destination: {error}"
                )))
            }
        }
        let mut source = tokio::fs::File::open(&source_path)
            .await
            .map_err(|error| copy_file_error(&error))?;
        let before = source
            .metadata()
            .await
            .map_err(|error| copy_file_error(&error))?;
        if before.len() != request.size_bytes {
            return Err(PublishError::Infrastructure(
                "copy source size differs from source ledger".to_owned(),
            ));
        }
        let before_modified = before.modified().map_err(|error| copy_file_error(&error))?;
        let parent = destination_path.parent().ok_or_else(|| {
            PublishError::Infrastructure("copy destination has no parent".to_owned())
        })?;
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| copy_file_error(&error))?;
        // Keep partial bytes private until the source checks succeed. The temp path's drop
        // removes failed/cancelled attempts; persist_noclobber never replaces another writer.
        // Use the same directory so publication cannot cross filesystems.
        let temporary =
            tempfile::NamedTempFile::new_in(parent).map_err(|error| copy_file_error(&error))?;
        let (file, temporary_path) = temporary.into_parts();
        let mut destination = tokio::fs::File::from_std(file);
        let written = match plan {
            CopyPlan::Single => io::copy(&mut source, &mut destination)
                .await
                .map_err(|error| copy_file_error(&error))?,
            CopyPlan::Multipart {
                part_bytes,
                part_count,
            } => {
                let mut total = 0;
                for _ in 0..part_count {
                    let length = part_bytes.min(request.size_bytes - total);
                    let mut part = (&mut source).take(length);
                    let copied = io::copy(&mut part, &mut destination)
                        .await
                        .map_err(|error| copy_file_error(&error))?;
                    if copied != length {
                        return Err(PublishError::Infrastructure(
                            "copy source ended before planned part boundary".to_owned(),
                        ));
                    }
                    total += copied;
                }
                total
            }
        };
        destination
            .flush()
            .await
            .map_err(|error| copy_file_error(&error))?;
        let after = source
            .metadata()
            .await
            .map_err(|error| copy_file_error(&error))?;
        if written != request.size_bytes
            || after.len() != before.len()
            || after.modified().map_err(|error| copy_file_error(&error))? != before_modified
        {
            return Err(PublishError::Infrastructure(
                "copy source changed during local copy".to_owned(),
            ));
        }
        // Close before publishing, including on Windows. flush above waits for Tokio writes.
        drop(destination);
        temporary_path
            .persist_noclobber(&destination_path)
            .map_err(|error| {
                map_file_create_only_error(
                    &request.destination_key,
                    &destination_path,
                    &error.error,
                )
            })?;
        Ok(())
    }

    async fn put_streaming_object(
        &self,
        request: StreamingPutObjectRequest,
    ) -> Result<(), PublishError> {
        let path = self.resolve_key_path(&request.key)?;
        let parent = path.parent().ok_or_else(|| {
            PublishError::Infrastructure(format!(
                "local object key {} did not resolve to a file path",
                request.key
            ))
        })?;
        tokio::fs::create_dir_all(parent).await.map_err(|error| {
            PublishError::Infrastructure(format!(
                "failed to create local object parent {}: {error}",
                parent.display()
            ))
        })?;

        let mut file = match request.write_mode {
            // CreateOnly => fail-on-exists, mirroring the non-streaming path and R2.
            ObjectWriteMode::CreateOnly => tokio::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
                .await
                .map_err(|error| map_file_create_only_error(&request.key, &path, &error))?,
            // OverwriteAllowed => current truncate/overwrite behaviour.
            ObjectWriteMode::OverwriteAllowed => {
                tokio::fs::File::create(&path).await.map_err(|error| {
                    PublishError::Infrastructure(format!(
                        "failed to create local object {}: {error}",
                        path.display()
                    ))
                })?
            }
        };
        let mut reader = request.body.into_async_read();
        let written = io::copy(&mut reader, &mut file).await.map_err(|error| {
            PublishError::Infrastructure(format!(
                "failed to stream local object {}: {error}",
                path.display()
            ))
        })?;
        file.flush().await.map_err(|error| {
            PublishError::Infrastructure(format!(
                "failed to flush local object {}: {error}",
                path.display()
            ))
        })?;
        if written != request.size_bytes {
            return Err(PublishError::Infrastructure(format!(
                "streamed local object {} wrote {written} bytes but expected {}",
                path.display(),
                request.size_bytes
            )));
        }
        Ok(())
    }

    async fn read_object_sha256_and_size_by_rehash(
        &self,
        key: &str,
    ) -> Result<Option<StreamingObjectRehash>, PublishError> {
        let path = self.resolve_key_path(key)?;
        let before = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(PublishError::Infrastructure(format!(
                    "failed to stat local object before rehash {}: {error}",
                    path.display()
                )))
            }
        };
        let before_modified = before.modified().map_err(|error| {
            PublishError::Infrastructure(format!(
                "failed to read local object modification time before rehash {}: {error}",
                path.display()
            ))
        })?;
        let bytes = fs::read(&path).map_err(|error| {
            PublishError::Infrastructure(format!(
                "failed to read local object for rehash {}: {error}",
                path.display()
            ))
        })?;
        let after = fs::metadata(&path).map_err(|error| {
            PublishError::Infrastructure(format!(
                "failed to stat local object after rehash {}: {error}",
                path.display()
            ))
        })?;
        let after_modified = after.modified().map_err(|error| {
            PublishError::Infrastructure(format!(
                "failed to read local object modification time after rehash {}: {error}",
                path.display()
            ))
        })?;
        if before.len() != after.len()
            || before_modified != after_modified
            || bytes.len() as u64 != before.len()
        {
            return Err(PublishError::Infrastructure(format!(
                "local object changed during bounded rehash {}",
                path.display()
            )));
        }
        let observed_last_modified: chrono::DateTime<chrono::Utc> = before_modified.into();
        let checksum_sha256 = String::from(Sha256Hex::of(&bytes));
        Ok(Some(StreamingObjectRehash {
            observed_e_tag: Some(checksum_sha256.clone()),
            checksum_sha256,
            size_bytes: bytes.len() as u64,
            observed_last_modified: Some(observed_last_modified.to_rfc3339()),
        }))
    }
}

fn list_error(folder: &Path, error: &std::io::Error) -> PublishError {
    PublishError::Infrastructure(format!(
        "failed to list local objects of {}: {error}",
        folder.display()
    ))
}

fn copy_file_error(error: &std::io::Error) -> PublishError {
    PublishError::Infrastructure(format!("failed to copy local object: {error}"))
}

/// Maps a `create_new(true)` open error for a `CreateOnly` local write.
///
/// An `AlreadyExists` io error means the key was already present (write-once
/// violation) and becomes [`PublishError::ObjectAlreadyExists`]; anything else stays a
/// generic infrastructure error.
fn map_file_create_only_error(key: &str, path: &Path, error: &std::io::Error) -> PublishError {
    if error.kind() == std::io::ErrorKind::AlreadyExists {
        return PublishError::ObjectAlreadyExists {
            key: key.to_owned(),
        };
    }
    PublishError::Infrastructure(format!(
        "failed to create local object {}: {error}",
        path.display()
    ))
}

fn validate_file_object_key(key: &str) -> Result<(), PublishError> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err(file_object_key_error("must not be empty"));
    }
    if trimmed != key {
        return Err(file_object_key_error(
            "must not contain leading or trailing whitespace",
        ));
    }
    if trimmed.starts_with('/') || trimmed.contains(':') {
        return Err(file_object_key_error("must be a relative provider key"));
    }
    if trimmed.contains('\\') || trimmed.contains("..") {
        return Err(file_object_key_error(
            "must not contain path traversal or backslash segments",
        ));
    }
    if trimmed
        .split('/')
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return Err(file_object_key_error(
            "must not contain empty, '.', or '..' path segments",
        ));
    }
    Ok(())
}

fn file_object_key_error(reason: &str) -> PublishError {
    PublishError::Infrastructure(format!("local object key {reason}"))
}
