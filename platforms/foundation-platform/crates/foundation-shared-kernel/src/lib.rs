//! Shared kernel types used across foundation-platform bounded contexts.
//!
//! Keep this crate intentionally small. It contains only cross-context identifiers, value
//! objects, and object storage layouts shared by Foundation capabilities.

/// Settings as clap arguments the environment gives, and what a command says it needs.
pub mod settings;

/// Strongly typed identifiers shared across contexts.
pub mod ids;

/// The codes and names of 한국표준산업분류.
pub mod industry_codes;

/// Image and document media: magic-byte format detection and content-addressed object keys.
pub mod media;

/// Provider-neutral object storage key value objects.
pub mod object_key;

/// Parcel Number Unit value object.
pub mod pnu;

/// Unescaping for provider text that arrives HTML-escaped.
pub mod provider_text;

/// Where a panic stops.
pub mod panics;

/// The address a staff member works from, for their audit events.
pub mod staff_address;

/// The stop signal every server drains on.
pub mod stop;

/// Where the vector tile runtime manifest lives in object storage.
pub mod vector_tile_manifest;

pub use ids::{
    AuditChangeId, AuditEventId, BuildingId, ClaimId, ComplexId, ContactId, ConversationId,
    ConversationPhotoId, ConversationReportId, DealLeadId, DealRequestId, DealStepId, DocumentId,
    DocumentReadingId, IdempotencyKey, ListingId, ListingReportId, MemberId, MessageId,
    NotificationId, OperatorActionId, OrganizationId, ParcelId, PhotoUploadId, PlaceId,
    ReviewDecisionId, ReviewItemId, StaffId, TermsDraftId, VectorTileDataRevisionId,
    VectorTileReleaseId, VectorTileRuntimeManifestId,
};
pub use media::{
    content_addressed_key, document_key, source_key, MediaFormat, Sha256Hex, Sha256HexError,
};
pub use object_key::{ObjectKey, ObjectKeyError, ObjectKeyPrefix};
pub use pnu::Pnu;
pub use provider_text::{decode_provider_html_text, entity_references};
