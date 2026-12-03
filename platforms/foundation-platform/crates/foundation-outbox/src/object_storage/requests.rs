//! Request/response value types and the smoke report for the object storage port.

pub use aws_sdk_s3::primitives::ByteStream;

/// Maximum bytes copied by a single S3 `CopyObject` request (5 GiB).
pub const SINGLE_COPY_MAX_BYTES: u64 = 5 * 1024 * 1024 * 1024;

// S3 multipart limits shared by streaming writes and server-side copy planning.
pub(super) const MAX_MULTIPART_PART_BYTES: u64 = 5 * 1024 * 1024 * 1024;
pub(super) const MAX_MULTIPART_PARTS: u16 = 10_000;

/// Server-side copy of one immutable object to an absent destination key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreateOnlyCopyObjectRequest {
    /// Existing provider-relative source key in the configured bucket.
    pub source_key: String,
    /// New provider-relative destination key in the same bucket.
    pub destination_key: String,
    /// Exact source size from the authoritative source ledger.
    pub size_bytes: u64,
    /// Single-copy threshold, normally [`SINGLE_COPY_MAX_BYTES`].
    ///
    /// Smaller positive values permit local tests to exercise multipart planning. Values above
    /// the provider limit are rejected before storage is accessed.
    pub single_copy_max_bytes: u64,
}

/// Write-once policy a caller selects for a single object write.
///
/// This is the storage-port half of the object commit protocol:
/// Bronze raw objects and immutable derived artifacts use
/// [`ObjectWriteMode::CreateOnly`] (R2 `If-None-Match: *`, local `create_new`).
/// Stable pointers and disposable smoke/scratch objects use
/// [`ObjectWriteMode::OverwriteAllowed`]. Iceberg owns Silver/Gold table-file
/// commit semantics rather than relying on this enum.
///
/// No `Default` is provided on purpose: every construction site must choose a mode
/// explicitly so the choice is compile-forced rather than inherited silently.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObjectWriteMode {
    /// Fail if the object key already exists (write-once). The adapter maps the
    /// provider's "already exists" signal to [`PublishError::ObjectAlreadyExists`].
    CreateOnly,
    /// Unconditionally write, overwriting any existing object at the key.
    OverwriteAllowed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// Request to write an object into the configured object storage provider.
pub struct PutObjectRequest {
    /// Provider-relative object key.
    pub key: String,
    /// Exact bytes to store at `key`.
    pub body: Vec<u8>,
    /// MIME content type attached to the object.
    pub content_type: String,
    /// Cache-Control header stored with the object.
    pub cache_control: String,
    /// Write-once policy for this object (no default — caller must choose).
    pub write_mode: ObjectWriteMode,
    /// Optional lowercase hex SHA-256 stored as the object's `x-amz-meta-sha256` user metadata.
    ///
    /// The non-streaming Bronze commit path stamps this so a later `CreateOnly` collision can be
    /// reconciled by checksum via [`ObjectStorageService::read_object_sha256`] (R2 `head_object`)
    /// without re-downloading the body. `None` leaves no checksum metadata.
    pub sha256: Option<String>,
}

/// Request to stream an object into the configured object storage provider.
pub struct StreamingPutObjectRequest {
    /// Provider-relative object key.
    pub key: String,
    /// MIME content type attached to the object.
    pub content_type: String,
    /// Cache-Control header stored with the object.
    pub cache_control: String,
    /// Expected stream length in bytes.
    pub size_bytes: u64,
    /// Provider byte stream to store at `key`.
    pub body: ByteStream,
    /// Write-once policy for this object (no default — caller must choose).
    pub write_mode: ObjectWriteMode,
    /// Optional lowercase hex SHA-256 stored as the object's `x-amz-meta-sha256` user metadata, as
    /// [`PutObjectRequest::sha256`]. A caller that hashed the bytes before sending them (a file
    /// spooled to disk as it arrived) stamps it, so a later
    /// [`ObjectStorageService::read_object_sha256`] finds the object; `None` leaves no checksum.
    ///
    /// [`ObjectStorageService::read_object_sha256`]: super::ObjectStorageService::read_object_sha256
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// Result of a successful object storage smoke round trip.
pub struct ObjectStorageSmokeReport {
    /// Object key used for the smoke object.
    pub key: String,
    /// Number of bytes written and read back exactly.
    pub bytes_verified: usize,
    /// Number of successful write requests in this smoke run.
    pub put_request_count: u64,
    /// Number of successful read requests in this smoke run.
    pub get_request_count: u64,
    /// Number of successful delete requests in this smoke run.
    pub delete_request_count: u64,
}

impl ObjectStorageSmokeReport {
    /// Renders this smoke report as Prometheus text exposition.
    ///
    /// The object key is intentionally not included as a label to avoid high-cardinality
    /// scrape output and accidental disclosure of provider-relative paths.
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        reason = "a gauge is an f64; the verified bytes stay exact below 2^53"
    )]
    pub fn to_prometheus_metrics(&self, source: &str) -> String {
        // A recorder of its own (`metrics-exporter-prometheus`): it writes `# HELP` and `# TYPE` and
        // escapes label values (root ADR-0410 R1, W126).
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        metrics::with_local_recorder(&recorder, || {
            metrics::describe_counter!(
                "foundation_platform_r2_smoke_request_total",
                "R2 smoke operation requests completed by the latest smoke run."
            );
            metrics::describe_gauge!(
                "foundation_platform_r2_smoke_bytes_verified",
                "Bytes written and read back exactly by the latest R2 smoke run."
            );
            for (operation, count) in [
                ("put", self.put_request_count),
                ("get", self.get_request_count),
                ("delete", self.delete_request_count),
            ] {
                metrics::counter!(
                    "foundation_platform_r2_smoke_request_total",
                    "source" => source.to_owned(),
                    "operation" => operation
                )
                .absolute(count);
            }
            metrics::gauge!(
                "foundation_platform_r2_smoke_bytes_verified",
                "source" => source.to_owned()
            )
            .set(self.bytes_verified as f64);
        });
        recorder.handle().render()
    }
}

/// Checksum + size of an existing object obtained by reading its bytes back and rehashing them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StreamingObjectRehash {
    /// Lowercase hex SHA-256 of the read-back bytes.
    pub checksum_sha256: String,
    /// Exact size in bytes of the read-back object.
    pub size_bytes: u64,
    /// Opaque storage entity tag observed for the stable read, when exposed by the adapter.
    pub observed_e_tag: Option<String>,
    /// Provider timestamp observed for the stable read, when the adapter exposes one.
    pub observed_last_modified: Option<String>,
}
