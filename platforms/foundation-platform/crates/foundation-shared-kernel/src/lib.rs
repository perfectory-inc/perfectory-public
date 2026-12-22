//! Shared kernel types used across foundation-platform bounded contexts.
//!
//! Keep this crate intentionally small. It contains only cross-context identifiers, value
//! objects, and event wire contracts shared by Foundation capabilities.

/// Settings as clap arguments the environment gives, and what a command says it needs.
pub mod settings;

/// Shared kernel error types.
pub mod errors;

/// Cross-context event wire contracts.
pub mod events;

/// Strongly typed identifiers shared across contexts.
pub mod ids;

/// How long a public service lets a request wait.
pub mod limits;

/// Image and document media: magic-byte format detection and content-addressed object keys.
pub mod media;

/// Provider-neutral object storage key value objects.
pub mod object_key;

/// Address template that turns an object key into a fetchable URL.
pub mod object_url_template;

/// Where a panic stops.
pub mod panics;

/// Parcel Number Unit value object.
pub mod pnu;

/// Unescaping for provider text that arrives HTML-escaped.
pub mod provider_text;

/// The stop signal every server drains on.
pub mod stop;

pub use errors::KernelError;
pub use ids::{
    BuildingId, ComplexId, ManufacturerId, ParcelId, PostgisProjectionRevisionId, PrincipalId,
    StaffId, VectorTileDataRevisionId, VectorTileReleaseId, VectorTileRuntimeManifestId,
};
pub use media::{
    content_addressed_key, document_key, source_key, MediaFormat, Sha256Hex, Sha256HexError,
};
pub use object_key::{ObjectKey, ObjectKeyError, ObjectKeyPrefix};
pub use object_url_template::{ObjectUrlTemplate, ObjectUrlTemplateError, OBJECT_KEY_PLACEHOLDER};
pub use pnu::Pnu;
pub use provider_text::{decode_provider_html_text, entity_references};
