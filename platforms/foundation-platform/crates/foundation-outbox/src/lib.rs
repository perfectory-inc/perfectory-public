//! Object storage adapters of foundation-platform, and the vector tile runtime manifest the tile
//! release writes through them ([`vector_tile_manifest`]),
//! and the edition every door reads ([`serving_edition`]).

#![deny(missing_docs)]

/// Error types the storage adapters return.
pub mod errors;
/// Object storage adapters used by Catalog runtime artifact publishing.
pub mod object_storage;
/// The edition of the parcels every door answers from.
pub mod serving_edition;
/// Writing the active v2 runtime manifest for the tile edge.
pub mod vector_tile_manifest;

pub use errors::PublishError;
pub use object_storage::{
    EvidenceByteReader, FileObjectStorage, LoggingObjectStorage, ObjectStorageService,
    ObjectStorageStreamingService, R2ObjectStorage,
};
