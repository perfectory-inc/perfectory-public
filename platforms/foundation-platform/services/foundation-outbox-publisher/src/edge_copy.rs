//! The copy the edge reads of the two files every door reads whole: the edition in service and what is closed.
//!
//! They are written to the work store, where the documents are. The tiles and the public files are still served at
//! Cloudflare, whose Workers read the lakehouse bucket.

use foundation_outbox::object_storage::{
    ObjectStorageService as _, ObjectWriteMode, PutObjectRequest, R2ObjectStorage,
    R2ObjectStorageConfig,
};

/// Makes the lakehouse bucket's copy of `key` what `store` holds: whether it was anything else.
///
/// The one lane that writes a file asks this after its write and at the start of its run, so a run cut between the two
/// leaves the next one to finish it.
///
/// # Errors
/// A store refuses, or `store` holds no `key`.
pub(crate) async fn keep(store: &R2ObjectStorage, key: &str) -> anyhow::Result<bool> {
    let body = store.get_object_bytes(key).await?;
    let edge = R2ObjectStorage::from_config(R2ObjectStorageConfig::from_env()?);
    if edge.object_exists(key).await? && edge.get_object_bytes(key).await? == body {
        return Ok(false);
    }
    edge.put_object(PutObjectRequest {
        key: key.to_owned(),
        body,
        content_type: "application/json".to_owned(),
        cache_control: "no-store".to_owned(),
        write_mode: ObjectWriteMode::OverwriteAllowed,
        sha256: None,
    })
    .await?;
    Ok(true)
}
