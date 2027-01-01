//! Where a lane puts the serving files: the work store in the tasks' own Region, which the data API reads.
//!
//! What goes into a file, what it is called and when the pointer moves is the writer's to say
//! (`foundation_serving_files::write`), and what goes away again the clearing's (`write::clear`).

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::Path;

use anyhow::Context as _;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use foundation_outbox::object_storage::{
    ConditionalWrite, ObjectWriteMode, PutObjectRequest, R2InventoryRequest, WorkStoreSettings,
};
use foundation_outbox::{ObjectStorageService as _, PublishError, R2ObjectStorage};
use foundation_serving_files::shape::EDITION_KEY;
use foundation_serving_files::write::clear::{Lying, Shelves};
use foundation_serving_files::write::Writer;
use foundation_serving_files::{read, write};

use crate::pipes;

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

impl read::Store for ServingStore {
    async fn read(&self, key: &str, range: Option<Range<u64>>) -> anyhow::Result<Bytes> {
        let bytes = match range {
            Some(Range { start, end }) => self.0.get_object_range(key, start, end - 1).await?,
            None => self.0.get_object_bytes(key).await?,
        };
        Ok(bytes.into())
    }
}

impl write::Store for ServingStore {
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

impl Shelves for ServingStore {
    async fn lying(&self, prefix: &str) -> anyhow::Result<Vec<Lying>> {
        let request = R2InventoryRequest::new(Some(prefix), Some(1000))?;
        let there = self.0.inventory_audit(request).await?;
        let lying = there.objects().iter().map(|object| {
            let since = object.last_modified.as_deref().unwrap_or_default();
            Ok(Lying {
                key: object.key.clone(),
                bytes: u64::try_from(object.size_bytes)?,
                since: DateTime::parse_from_rfc3339(since)
                    .with_context(|| format!("since when {} lies there: {since:?}", object.key))?
                    .to_utc(),
            })
        });
        lying.collect()
    }

    async fn remove(&self, key: &str) -> anyhow::Result<()> {
        Ok(self.0.delete_object(key).await?)
    }
}

/// `clear-serving-files`: takes away what no list of the pointer names any more, where the lanes make the datasets `made`;
/// as a `preview` it says what that would be, and takes nothing.
///
/// # Errors
///
/// As [`Writer::clear`], or the environment names no store.
pub async fn clear(made: BTreeSet<String>, preview: bool) -> anyhow::Result<()> {
    let writer = Writer::new(ServingStore::from_env().await?, "clearing");
    let cleared = writer.clear(&made, Utc::now(), preview).await?;
    let changed = !cleared.gone.is_empty() || !cleared.out_of_service.is_empty();
    let summary = serde_json::to_value(cleared)?;
    if preview {
        println!("serving-clearing preview {summary}");
        return Ok(());
    }
    println!("serving-clearing {summary}");
    let word = if changed { "changed" } else { "unchanged" };
    pipes::outcome(word, Some(&summary));
    Ok(())
}
