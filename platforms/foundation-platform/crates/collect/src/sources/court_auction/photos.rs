//! The photos an answer carries as base64: each is stored once in the shared store, and its hash takes its place.

use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
};

use base64::Engine as _;
use foundation_outbox::ObjectStorageService;
use foundation_shared_kernel::{MediaFormat, ObjectKeyPrefix, Sha256Hex};
use futures_util::stream::{self, StreamExt as _};
use serde::Serialize;
use serde_json::{json, Value as JsonValue};

use super::details::ItemDetail;
use crate::media_store::{store_bytes, Stored, StoredMedia};

/// What the photos of a run came to.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Photos {
    pub photos: usize,
    pub stored: usize,
    pub deduplicated: usize,
    pub bytes_stored: u64,
    pub not_stored: usize,
}

impl Photos {
    /// Adds another answer's.
    pub fn absorb(&mut self, other: Self) {
        self.photos += other.photos;
        self.stored += other.stored;
        self.deduplicated += other.deduplicated;
        self.bytes_stored += other.bytes_stored;
        self.not_stored += other.not_stored;
    }
}

/// Where the photos of a run go.
pub struct PhotoStore<'a> {
    prefix: ObjectKeyPrefix,
    storage: &'a dyn ObjectStorageService,
    /// What this run has stored, by the hash of what came: the properties of a case answer the same photos.
    known: Mutex<HashMap<String, StoredMedia>>,
}

impl<'a> PhotoStore<'a> {
    pub fn new(prefix: ObjectKeyPrefix, storage: &'a dyn ObjectStorageService) -> Self {
        Self {
            prefix,
            storage,
            known: Mutex::default(),
        }
    }

    fn known(&self) -> anyhow::Result<std::sync::MutexGuard<'_, HashMap<String, StoredMedia>>> {
        self.known
            .lock()
            .map_err(|_| anyhow::anyhow!("the known photos lock was poisoned"))
    }

    async fn store(&self, received: &str, bytes: &[u8], most: u64) -> anyhow::Result<Photos> {
        let mut tally = Photos::default();
        let media = match store_bytes(bytes, &self.prefix, self.storage, most).await? {
            Stored::New(media) => {
                tally.stored = 1;
                tally.bytes_stored = media.size_bytes;
                media
            }
            Stored::Deduplicated(media) => {
                tally.deduplicated = 1;
                media
            }
            Stored::Oversize | Stored::UnknownFormat | Stored::Gone => return Ok(tally),
        };
        self.known()?.insert(received.to_owned(), media);
        Ok(tally)
    }
}

/// Puts `sha256:<hex>` of what the store holds in the place of each photo of `result`, with its facts beside it and those
/// of the file that came as `source_*`. A photo that does not decode, is no image or is too large is stored nowhere and
/// leaves `null`.
///
/// # Errors
/// The store refuses.
pub async fn keep(
    result: &mut JsonValue,
    detail: &ItemDetail,
    store: &PhotoStore<'_>,
) -> anyhow::Result<Photos> {
    let mut tally = Photos::default();
    let field = detail.photo_file_field.as_str();
    let Some(photos) = result[&detail.photos.list_field].as_array_mut() else {
        return Ok(tally);
    };
    let mut decoded = Vec::new();
    for photo in photos {
        let Some(encoded) = photo[field].as_str() else {
            continue;
        };
        tally.photos += 1;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .ok()
            .filter(|bytes| MediaFormat::sniff(bytes).is_some())
            .filter(|bytes| bytes.len() as u64 <= detail.photo_max_bytes);
        photo[field] = JsonValue::Null;
        if let Some(bytes) = bytes {
            decoded.push((photo, String::from(Sha256Hex::of(&bytes)), bytes));
        }
    }
    let fresh: Vec<_> = {
        let (known, mut asked) = (store.known()?, HashSet::new());
        decoded
            .iter()
            .filter(|(_, received, _)| !known.contains_key(received) && asked.insert(received))
            .collect()
    };
    tally.deduplicated = decoded.len() - fresh.len();
    // Built here, run only as the stream polls them: a closure held by the stream is not general enough to be sent.
    let stores: Vec<_> = fresh
        .into_iter()
        .map(|(_, received, bytes)| store.store(received, bytes, detail.photo_max_bytes))
        .collect();
    let mut stores = stream::iter(stores).buffer_unordered(detail.photos_at_once.max(1));
    while let Some(stored) = stores.next().await {
        tally.absorb(stored?);
    }
    drop(stores);
    let known = store.known()?;
    let mut named = 0;
    for (photo, received, _) in decoded {
        let Some(media) = known.get(&received) else {
            continue;
        };
        named += 1;
        photo[field] = json!(format!("sha256:{}", media.sha256));
        photo["sha256"] = json!(media.sha256);
        photo["media_format"] = json!(media.media_format);
        photo["size_bytes"] = json!(media.size_bytes);
        if let Some(source) = &media.source {
            photo["source_sha256"] = json!(source.sha256);
            photo["source_media_format"] = json!(source.media_format);
            photo["source_size_bytes"] = json!(source.size_bytes);
        }
    }
    tally.not_stored = tally.photos - named;
    Ok(tally)
}

#[cfg(test)]
mod tests {
    use foundation_outbox::FileObjectStorage;

    use super::*;
    use crate::sources::{court_auction::Court, onbid};

    fn jpeg() -> anyhow::Result<Vec<u8>> {
        let mut pixels = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut pixels, 90).encode(
            &[90_u8; 8 * 8 * 3],
            8,
            8,
            image::ExtendedColorType::Rgb8,
        )?;
        Ok(pixels)
    }

    #[tokio::test]
    async fn a_photo_is_stored_once_and_its_hash_takes_its_place() -> anyhow::Result<()> {
        let court = Court::compiled()?;
        let root = tempfile::tempdir()?;
        let storage = FileObjectStorage::new(root.path())?;
        let store = PhotoStore::new(onbid::media_prefix()?, &storage);
        let pixels = jpeg()?;
        let sha256 = String::from(Sha256Hex::of(&pixels));
        let photo = base64::engine::general_purpose::STANDARD.encode(&pixels);
        let answer = || {
            json!({"csPicLst": [
                {"picFile": photo, "cortAuctnPicSeq": "1"},
                {"picFile": photo, "cortAuctnPicSeq": "2"},
                {"picFile": "not base64 !", "cortAuctnPicSeq": "3"},
            ]})
        };
        let mut first = answer();
        let tally = keep(&mut first, &court.item_detail, &store).await?;
        let counts = (tally.photos, tally.stored, tally.deduplicated);
        assert_eq!((counts, tally.not_stored), ((3, 1, 1), 1));
        let photos = &first["csPicLst"];
        for photo in [&photos[0], &photos[1]] {
            assert_eq!(photo["picFile"], format!("sha256:{sha256}"));
            assert_eq!(
                (&photo["sha256"], &photo["media_format"]),
                (&json!(sha256), &json!("jpg"))
            );
        }
        assert_eq!(photos[2]["picFile"], JsonValue::Null);
        let key = format!("media/display/sha256/{sha256}.jpg");
        assert!(storage.read_object_sha256(&key).await?.is_some());
        // Another property of the case answers the same photos.
        let again = keep(&mut answer(), &court.item_detail, &store).await?;
        assert_eq!((again.stored, again.deduplicated), (0, 2));
        Ok(())
    }
}
