//! Current Gold data pointers for industrial-complex heavy detail artifacts.

use chrono::{DateTime, Utc};
use foundation_shared_kernel::ids::{ComplexId, FileAssetId, SourceRecordId};
use foundation_shared_kernel::{ObjectKey, ObjectUrlTemplate};
use serde::{Deserialize, Serialize};

/// Thin Lakehouse read model that points to R2/Iceberg Gold artifacts.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndustrialComplexGoldPointer {
    /// Industrial complex whose heavy detail is represented by this pointer.
    pub complex_id: ComplexId,
    /// Active Gold artifact version.
    pub current_version: String,
    /// Previously active Gold artifact version, when one existed.
    pub previous_version: Option<String>,
    /// File asset row for the Gold profile artifact.
    pub profile_file_asset_id: FileAssetId,
    /// Provider-neutral object key for the Gold profile artifact.
    pub profile_object_key: ObjectKey,
    /// Address template that turns either object key of this pointer into a fetchable URL.
    pub profile_url_template: ObjectUrlTemplate,
    /// File asset row for the optional spatial locator artifact.
    pub spatial_locator_file_asset_id: Option<FileAssetId>,
    /// Provider-neutral object key for the optional spatial locator artifact.
    pub spatial_locator_object_key: Option<ObjectKey>,
    /// Source record row that describes the publish input.
    pub source_record_id: SourceRecordId,
    /// Source snapshot represented by this Gold artifact.
    pub source_snapshot_id: String,
    /// Iceberg snapshot id represented by this Gold artifact.
    pub iceberg_snapshot_id: String,
    /// Number of profile rows represented by the artifact.
    pub profile_row_count: u64,
    /// SHA-256 checksum for the profile artifact.
    pub profile_checksum_sha256: String,
    /// UTC timestamp when the pointer was published.
    pub published_at: DateTime<Utc>,
    /// UTC timestamp when the pointer row was last updated.
    pub updated_at: DateTime<Utc>,
    /// Monotonic version used for optimistic concurrency.
    pub version: i64,
}
