//! Where a lane puts the serving files: the work store in the tasks' own Region, which the data API reads.
//!
//! What goes into a file, what it is called and when the pointer moves is the writer's to say
//! (`foundation_serving_files::write`).

use std::ops::Range;
use std::path::Path;

use anyhow::ensure;
use bytes::Bytes;
use foundation_outbox::object_storage::{
    ConditionalWrite, ObjectWriteMode, PutObjectRequest, WorkStoreSettings,
};
use foundation_outbox::{ObjectStorageService as _, PublishError, R2ObjectStorage};
use foundation_serving_files::shape::EDITION_KEY;
use foundation_serving_files::write::Store;

#[cfg(test)]
mod tests;

/// The name of the edition whose parcels are those of the place registry at `release`, its last commit that changed a
/// place (`load_input_pin`). Every lane names it so, and what all of them built of one release comes into service at once.
#[must_use]
pub fn edition_of(release: i64) -> String {
    release.to_string()
}

/// The work store, as the writer of the serving files uses it.
#[derive(Clone, Debug)]
pub struct ServingStore(R2ObjectStorage);

impl ServingStore {
    /// The work store the environment names, as the task's own role.
    ///
    /// # Errors
    ///
    /// The environment names none, or its key namespace is unusable.
    pub async fn from_env() -> anyhow::Result<Self> {
        let settings = WorkStoreSettings::from_env()?;
        Ok(Self(R2ObjectStorage::work_store(&settings).await?))
    }
}

impl Store for ServingStore {
    async fn get(&self, key: &str) -> anyhow::Result<Bytes> {
        Ok(self.0.get_object_bytes(key).await?.into())
    }

    async fn range(&self, key: &str, range: Range<u64>) -> anyhow::Result<Bytes> {
        ensure!(!range.is_empty(), "no byte of {key} is asked for");
        let bytes = self.0.get_object_range(key, range.start, range.end - 1);
        Ok(bytes.await?.into())
    }

    async fn put(&self, key: &str, bytes: Bytes) -> anyhow::Result<()> {
        let request = PutObjectRequest {
            key: key.to_owned(),
            body: bytes.into(),
            content_type: "application/octet-stream".to_owned(),
            cache_control: "public, max-age=31536000, immutable".to_owned(),
            write_mode: ObjectWriteMode::OverwriteAllowed,
            sha256: None,
        };
        Ok(self.0.put_object(request).await?)
    }

    async fn put_file(&self, key: &str, path: &Path) -> anyhow::Result<()> {
        self.0.put_file(key, path).await?;
        Ok(())
    }

    async fn pointer(&self) -> anyhow::Result<Option<(Bytes, String)>> {
        if !self.0.object_exists(EDITION_KEY).await? {
            return Ok(None);
        }
        let (bytes, version) = self.0.get_object_bytes_and_e_tag(EDITION_KEY).await?;
        Ok(Some((bytes.into(), version)))
    }

    async fn move_pointer(&self, bytes: Bytes, held: Option<&str>) -> anyhow::Result<bool> {
        let request = PutObjectRequest {
            key: EDITION_KEY.to_owned(),
            body: bytes.into(),
            content_type: "application/json".to_owned(),
            cache_control: "no-store".to_owned(),
            write_mode: ObjectWriteMode::OverwriteAllowed,
            sha256: None,
        };
        if let Some(held) = held {
            let write = self.0.put_object_if_match(request, held).await?;
            return Ok(write == ConditionalWrite::Written);
        }
        let first = PutObjectRequest {
            write_mode: ObjectWriteMode::CreateOnly,
            ..request
        };
        match self.0.put_object(first).await {
            Ok(()) => Ok(true),
            Err(PublishError::ObjectAlreadyExists { .. }) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
}
