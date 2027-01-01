//! Where the vector tile runtime manifest lives in object storage.

use crate::ids::VectorTileRuntimeManifestId;

/// Returns the only valid immutable v2 manifest object key for an identifier.
#[must_use]
pub fn vector_tile_runtime_manifest_object_key(manifest_id: VectorTileRuntimeManifestId) -> String {
    format!("gold/vector-tiles/manifests/{manifest_id}.json")
}

/// The object the tile edge serves as the active v2 runtime manifest: the same
/// bytes as the immutable copy under `vector_tile_runtime_manifest_object_key`, rewritten on every
/// publication.
pub const VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY: &str =
    "gold/vector-tiles/runtime-manifest.json";
