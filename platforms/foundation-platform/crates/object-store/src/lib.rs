//! The object store: R2 and the local files that stand in for it, and where each lane's objects are.

#![deny(missing_docs)]

use async_trait::async_trait;

#[allow(
    missing_docs,
    clippy::nursery,
    clippy::pedantic,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used
)]
pub mod by_pnu_gateway_contract;
#[rustfmt::skip]
#[allow(
    missing_docs,
    clippy::nursery,
    clippy::pedantic,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used
)]
pub mod host_document_schemas;
mod copy;
mod error;
mod file;
mod inventory;
mod logging;
#[allow(
    missing_docs,
    clippy::nursery,
    clippy::pedantic,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used
)]
pub mod profile_gateway_contract;
mod r2;
#[allow(
    missing_docs,
    clippy::nursery,
    clippy::pedantic,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used
)]
pub mod r2_layout;
mod requests;
#[allow(
    missing_docs,
    clippy::nursery,
    clippy::pedantic,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used
)]
pub mod schema_registry;
mod serving_file;

pub use copy::create_only_copy_and_rehash;
pub use error::StoreError;
pub use file::FileObjectStorage;
pub use inventory::{
    normalize_r2_inventory_prefix, R2InventoryAuditReport, R2InventoryObject, R2InventoryReport,
    R2InventoryRequest, DEFAULT_R2_INVENTORY_MAX_KEYS, MAX_R2_INVENTORY_MAX_KEYS,
};
pub use logging::LoggingObjectStorage;
pub use r2::{
    r2_bytes_written, ConditionalWrite, KeyNamespaceSettings, LakehouseBucket, LakehouseReaderKeys,
    LakehouseReaderSettings, LakehouseWriterKeys, LakehouseWriterSettings, R2KeyNamespace,
    R2MultipartUploadReport, R2MultipartUploadWriter, R2ObjectStorage, R2ObjectStorageConfig,
    R2ReadRequestMetrics, R2SeekableObjectReader, RUNTIME_ENVIRONMENT_ENV, STAGING_KEY_PREFIX,
    STAGING_MULTIPART_THRESHOLD_ENV,
};
pub use r2::{
    task_role_credentials, OpenObject, WorkStoreSettings, WORK_BUCKET_ENV, WORK_REGION_ENV,
};
pub use requests::{
    ByteStream, CreateOnlyCopyObjectRequest, ObjectWriteMode, PutObjectRequest,
    StreamingObjectRehash, StreamingPutObjectRequest, SINGLE_COPY_MAX_BYTES,
};

pub use serving_file::{
    keep_editions_in, names_index, names_snapshot, part_path, search_only_key, settle_parts,
    settled_parts, write_record, NamesAbout, SaidNames, ServingFile, ServingFileKind,
    ServingFileStore, ServingParts, DEAL_YEARS, FACTORY_POINTS, NEARBY_COPY, PARCEL_COPY,
};

// Pure helpers exercised by the unit tests via `super::`. Brought into the
// `object_storage` namespace only under `cfg(test)` so the in-module test submodule
// resolves them at `super::*` exactly as before, with no unused import in normal builds.
#[cfg(test)]
use r2::{
    is_create_only_already_exists_response, r2_range_header, r2_range_windows,
    streaming_put_requires_multipart, validate_r2_rehash_identity_stable,
    R2ObjectVersionFingerprint, R2RangeHasher,
};

#[async_trait]
#[allow(clippy::module_name_repetitions)]
/// Provider-neutral object storage write port.
pub trait ObjectStorageService: Send + Sync {
    /// Writes an object to the configured storage provider.
    ///
    /// # Errors
    ///
    /// Returns `StoreError` when the provider rejects the write or cannot be reached.
    async fn put_object(&self, request: PutObjectRequest) -> Result<(), StoreError>;

    /// Reads back the stored SHA-256 checksum of an existing object, when present.
    ///
    /// Backs the recoverable Bronze commit protocol: when a `CreateOnly` write collides
    /// and no `bronze_object` row exists yet, the committer compares this stored checksum against the
    /// payload it just computed to decide RECOVER vs quarantine. R2 reads it from the
    /// `x-amz-meta-sha256` user metadata via `head_object`; the local adapter rehashes the existing
    /// file bytes. Returns `Ok(None)` when the object exists but carries no checksum metadata.
    ///
    /// Not an existence probe: an object another tool wrote or copied without the metadata answers
    /// `None` too. A decision that depends on presence asks a HEAD (`R2ObjectStorage::object_exists`);
    /// taking this `None` for "no index yet" restarted the industrial-complex index at generation 1
    /// (2026-12-10, W135).
    ///
    /// # Errors
    ///
    /// Returns `StoreError` when the provider rejects the read or cannot be reached.
    async fn read_object_sha256(&self, key: &str) -> Result<Option<String>, StoreError>;

    /// Reads a whole stored object back, for a derivative made from a stored original (root
    /// A photo's renditions are made from the original in the store, not from a second
    /// download). The default fails closed for adapters that do not read.
    ///
    /// # Errors
    ///
    /// Returns `StoreError` when the object is absent, the provider rejects the read, or the
    /// adapter does not read.
    async fn read_object_bytes(&self, key: &str) -> Result<Vec<u8>, StoreError> {
        Err(StoreError::Infrastructure(format!(
            "object storage adapter does not read objects back ({key})"
        )))
    }
}

#[async_trait]
#[allow(clippy::module_name_repetitions)]
/// Narrow read port for small immutable control-evidence objects.
pub trait EvidenceByteReader: Send + Sync {
    /// Reads the exact bytes whose digest and JSON claims will be sealed.
    ///
    /// # Errors
    /// Returns `StoreError` when the provider rejects the read or the body cannot be collected.
    async fn read_evidence_bytes(&self, key: &str) -> Result<Vec<u8>, StoreError>;
}

#[async_trait]
#[allow(clippy::module_name_repetitions)]
/// Provider-neutral streaming object storage write port for large immutable objects.
pub trait ObjectStorageStreamingService: Send + Sync {
    /// Copies an immutable object without replacing an existing destination.
    ///
    /// Call [`create_only_copy_and_rehash`] to verify copied bytes against source ledger evidence
    /// and reconcile an already-existing destination. The default fails closed for adapters that
    /// do not support server-side copying.
    ///
    /// # Errors
    /// Returns `ObjectAlreadyExists` for an existing destination, or an infrastructure/provider
    /// error for unsupported configuration, invalid requests, or failed copies.
    async fn copy_object_create_only(
        &self,
        _request: CreateOnlyCopyObjectRequest,
    ) -> Result<(), StoreError> {
        Err(StoreError::Infrastructure(
            "object storage adapter does not support create-only server-side copy".to_owned(),
        ))
    }

    /// Streams an object to the configured storage provider.
    ///
    /// # Errors
    ///
    /// Returns `StoreError` when the provider rejects the write or cannot be reached.
    async fn put_streaming_object(
        &self,
        request: StreamingPutObjectRequest,
    ) -> Result<(), StoreError>;

    /// Reads an existing object's bytes back and rehashes them to obtain its checksum + size.
    ///
    /// Backs the *streaming* recoverable Bronze commit protocol: a streaming write never
    /// stamps `x-amz-meta-sha256` (the checksum is known only post-stream), so a `CreateOnly`
    /// collision with no `bronze_object` row cannot be reconciled by HEAD metadata like the
    /// in-memory page path — the committer must read the existing object back and rehash it. R2
    /// reads it with bounded byte-range retries; the local adapter reads the file. Returns
    /// `Ok(None)` only when the object is absent at read time (a TOCTOU race after the `412`).
    ///
    /// # Errors
    ///
    /// Returns `StoreError` when the provider rejects the read or the body cannot be read.
    async fn read_object_sha256_and_size_by_rehash(
        &self,
        key: &str,
    ) -> Result<Option<StreamingObjectRehash>, StoreError>;

    /// The size of the object at `key`, or `None` when there is none. R2 answers it with a HEAD, so a caller knows an
    /// object of gigabytes is there without reading it.
    ///
    /// # Errors
    ///
    /// Returns `StoreError` when the provider rejects the question; a failure is never an absence.
    async fn object_size(&self, key: &str) -> Result<Option<u64>, StoreError> {
        Ok(self
            .read_object_sha256_and_size_by_rehash(key)
            .await?
            .map(|held| held.size_bytes))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod copy_tests;
