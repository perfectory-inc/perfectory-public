//! The one content-addressed media store every photo source writes to:
//! 공매 downloads (`sources/onbid/media.rs`) and 경매 photos both end in [`store_bytes`], so
//! the key, the format sniffing, the size cap, the dedup and the cache policy cannot differ between
//! sources. A photo's display sizes are made at the edge when it is viewed.
//!
//! A raster no screen reads (BMP, TIFF) is kept byte for byte under
//! `<prefix>/received/sha256/`, and its lossless PNG display master is what lands in the served store:
//! the photo index, the edge and every screen see only the master.

use anyhow::{ensure, Context as _};
use foundation_outbox::errors::PublishError;
use foundation_outbox::object_storage::{
    ByteStream, ObjectStorageStreamingService, ObjectWriteMode, PutObjectRequest,
    StreamingPutObjectRequest,
};
use foundation_outbox::ObjectStorageService;
use foundation_shared_kernel::{
    content_addressed_key, document_key, source_key, MediaFormat, ObjectKey, ObjectKeyPrefix,
    Sha256Hex,
};
use sha2::{Digest as _, Sha256};
use std::sync::OnceLock;
use tokio::io::AsyncWriteExt as _;

use crate::html::asks_to_sign_in;

const CONNECTIONS: &str = include_str!("../../../config/r2-connections.contract.json");

/// What the store reads of the connection contract's `parcel_media`: the `Cache-Control` the edge
/// serves every media object with, and the decode cap of a received image (a compression bomb is
/// refused before decoding).
#[derive(Debug, serde::Deserialize)]
struct ParcelMedia {
    cache_control: String,
    max_source_pixels: u64,
}

fn parcel_media() -> anyhow::Result<&'static ParcelMedia> {
    static POLICY: OnceLock<Result<ParcelMedia, String>> = OnceLock::new();
    POLICY
        .get_or_init(|| {
            serde_json::from_str::<serde_json::Value>(CONNECTIONS)
                .and_then(|contract| serde_json::from_value(contract["parcel_media"].clone()))
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|error| anyhow::anyhow!("parcel_media does not parse: {error}"))
}

/// The content-addressed facts a stored (or already-present) media file yields for a Silver photo
/// index. Identical bytes always give the same three, so a re-seen or deduplicated file still maps.
pub struct StoredMedia {
    pub sha256: String,
    /// `MediaFormat::extension` of the stored file.
    pub media_format: String,
    pub size_bytes: u64,
    /// The longest side its header declares, when stored this run and readable.
    pub longest_px: Option<u32>,
    /// The file as received, when it is not one the screens read and this is its display master:
    /// kept under `<prefix>/received/sha256/`, named in the Bronze line beside it.
    pub source: Option<SourceMedia>,
}

/// A received file kept as is beside its display master.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SourceMedia {
    pub sha256: String,
    /// `MediaFormat::extension` of the received file (`bmp`, `tif`).
    pub media_format: String,
    pub size_bytes: u64,
}

/// What storing one file came to.
pub enum Stored {
    New(StoredMedia),
    Deduplicated(StoredMedia),
    Oversize,
    /// The bytes are no format the store reads (an expired link's HTML page), or a raster no
    /// screen reads that does not decode into a display master (kept as received all the same).
    UnknownFormat,
    /// A fetching caller's answer, never [`store_bytes`]'s: the provider answered 4xx, the link is
    /// gone and asking again will not bring it back.
    Gone,
}

/// Stores media bytes already in hand once, under their content hash (`<prefix>/display/sha256/<hex>.<ext>`,
/// write-once): an over-cap file or an unknown format is not stored, an existing key is a dedup. A
/// raster no screen reads is kept as received under [`source_key`] and its display master is stored
/// in its place: the answer names the master, with the received file as `source`.
///
/// # Errors
/// The store refused the HEAD or the write (retried by a later run).
pub async fn store_bytes(
    bytes: &[u8],
    prefix: &ObjectKeyPrefix,
    storage: &dyn ObjectStorageService,
    max_file_bytes: u64,
) -> anyhow::Result<Stored> {
    // A chunked response carries no length; the same cap still holds once the bytes are in hand.
    if bytes.len() as u64 > max_file_bytes {
        return Ok(Stored::Oversize);
    }
    let Some(format) = MediaFormat::sniff(bytes) else {
        return Ok(Stored::UnknownFormat);
    };
    if format.is_served() {
        return store_served(bytes, format, prefix, storage).await;
    }
    let hash = Sha256Hex::of(bytes);
    let kept = source_key(prefix, &hash, format).context("media source key is invalid")?;
    put_once(storage, &kept, bytes.to_vec(), format, &hash).await?;
    let source = SourceMedia {
        sha256: hash.as_str().to_owned(),
        media_format: format.extension().to_owned(),
        size_bytes: bytes.len() as u64,
    };
    let Some(master) = shown_master(bytes).await? else {
        return Ok(Stored::UnknownFormat);
    };
    Ok(
        match store_served(&master, MediaFormat::Png, prefix, storage).await? {
            Stored::New(media) => Stored::New(StoredMedia {
                source: Some(source),
                ..media
            }),
            Stored::Deduplicated(media) => Stored::Deduplicated(StoredMedia {
                source: Some(source),
                ..media
            }),
            other => other,
        },
    )
}

/// The lossless PNG every screen reads in place of a raster none does (BMP, TIFF); `None` when it does not decode.
///
/// # Errors
/// The connection contract does not parse, or the decoding task panicked.
pub async fn shown_master(received: &[u8]) -> anyhow::Result<Option<Vec<u8>>> {
    let max_pixels = parcel_media()?.max_source_pixels;
    let bytes = received.to_vec();
    // Decoding and PNG encoding are CPU work: off the async workers.
    let master = tokio::task::spawn_blocking(move || {
        foundation_media_originals::display_master(&bytes, max_pixels)
    })
    .await
    .context("the display master task panicked")?;
    if let Err(error) = &master {
        let sha256 = Sha256Hex::of(received);
        tracing::warn!(error = %error, sha256 = sha256.as_str(), "a raster gives no display master");
    }
    Ok(master.ok())
}

/// The two ports an attachment is stored through: the HEAD that finds its content key already there,
/// so a file seen before is not sent again, and the streaming put that sends a spooled file from disk.
#[derive(Clone, Copy)]
pub struct MediaStore<'a> {
    pub head: &'a dyn ObjectStorageService,
    pub stream: &'a dyn ObjectStorageStreamingService,
}

#[cfg(any(test, feature = "test-fixtures"))]
impl<'a> MediaStore<'a> {
    /// Both ports of one adapter that is both (the file store the tests write to).
    pub fn of<Storage>(storage: &'a Storage) -> Self
    where
        Storage: ObjectStorageService + ObjectStorageStreamingService,
    {
        Self {
            head: storage,
            stream: storage,
        }
    }
}

/// How much of a spooled file stays in memory for its format and image size: every signature but
/// HWP's is a prefix (the spool watches for that one across the whole file), and an image's header
/// lies in its first kilobytes.
const SPOOL_HEAD_BYTES: usize = 1 << 20;
/// How much of a spooled file's start is kept beside it, for a caller that reads what a file that is
/// not the file says (a CAPTCHA or error page).
const SPOOL_START_BYTES: usize = 4096;

/// How a provider's page in place of a file tells itself. `<` alone does not: a file its owner's document guard wrapped
/// starts with it too, and is kept.
const PAGE: [&str; 3] = ["<!doctype html", "<html", "<script"];

/// A file written to disk as it arrives and hashed chunk by chunk (2026-11-23
/// revision §3), so a file of any size passes through one chunk of memory: holding a notice
/// attachment whole, and a copy of it for the put, took Factory-on's first run to 977.6 MB under its
/// 1 GB cap (2026-11-22). Bytes past `max_bytes` are hashed and counted but not kept: the file is then
/// `oversize` and is not stored.
pub struct Spool {
    file: tokio::fs::File,
    path: tempfile::TempPath,
    hasher: Sha256,
    size_bytes: u64,
    max_bytes: u64,
    head: Vec<u8>,
    /// The last bytes seen, so the HWP signature split across two chunks is still found.
    tail: Vec<u8>,
    has_hwp_signature: bool,
}

/// A spooled file: its hash, length and format, and the file on disk, removed when this drops.
pub struct Spooled {
    path: tempfile::TempPath,
    pub sha256: Sha256Hex,
    pub size_bytes: u64,
    pub format: MediaFormat,
    /// Whether [`MediaFormat::sniff`] names the format: a photo source stores only such a file.
    pub shown: bool,
    /// The file's first bytes (at most [`SPOOL_START_BYTES`]).
    pub start: Vec<u8>,
    pub oversize: bool,
    /// The answer calls itself a file (`Content-Disposition`), which a login or an error page does not.
    pub attached: bool,
    asks_to_sign_in: bool,
    longest_px: Option<u32>,
}

impl Spooled {
    /// Whether a page that asks to sign in came in the file's place: the provider refuses the collector its files.
    #[must_use]
    pub const fn is_refusal(&self) -> bool {
        self.asks_to_sign_in && !self.attached
    }

    /// Whether nothing or a page came: no signature names its format, and its start is empty or holds a page's mark.
    #[must_use]
    pub fn is_no_file(&self) -> bool {
        let start = String::from_utf8_lossy(&self.start).to_ascii_lowercase();
        self.format == MediaFormat::Binary
            && (start.is_empty() || PAGE.iter().any(|mark| start.contains(mark)))
    }
}

impl Spool {
    /// A spool under the process's temporary directory (the unit's private `/tmp`).
    ///
    /// # Errors
    /// The temporary file could not be made.
    pub fn create(max_bytes: u64) -> anyhow::Result<Self> {
        let (file, path) = tempfile::NamedTempFile::new()
            .context("failed to create a spool file")?
            .into_parts();
        Ok(Self {
            file: tokio::fs::File::from_std(file),
            path,
            hasher: Sha256::new(),
            size_bytes: 0,
            max_bytes,
            head: Vec::new(),
            tail: Vec::new(),
            has_hwp_signature: false,
        })
    }

    /// Takes the next chunk of the file.
    ///
    /// # Errors
    /// The spool file could not be written.
    pub async fn push(&mut self, chunk: &[u8]) -> anyhow::Result<()> {
        self.hasher.update(chunk);
        let room = usize::try_from(self.max_bytes.saturating_sub(self.size_bytes))
            .unwrap_or(usize::MAX)
            .min(chunk.len());
        self.file
            .write_all(&chunk[..room])
            .await
            .context("failed to write the spool file")?;
        self.size_bytes += chunk.len() as u64;
        let head_room = SPOOL_HEAD_BYTES
            .saturating_sub(self.head.len())
            .min(chunk.len());
        self.head.extend_from_slice(&chunk[..head_room]);
        if !self.has_hwp_signature {
            self.watch(chunk);
        }
        Ok(())
    }

    /// Whether [`MediaFormat::HWP_SIGNATURE`] went by, inside this chunk or across its edge.
    fn watch(&mut self, chunk: &[u8]) {
        let signature = MediaFormat::HWP_SIGNATURE;
        let edge = signature.len() - 1;
        let mut window = std::mem::take(&mut self.tail);
        window.extend_from_slice(&chunk[..chunk.len().min(edge)]);
        self.has_hwp_signature = contains(&window, signature) || contains(chunk, signature);
        self.tail = if chunk.len() >= edge {
            chunk[chunk.len() - edge..].to_vec()
        } else {
            window[window.len().saturating_sub(edge)..].to_vec()
        };
    }

    /// The file as spooled.
    ///
    /// # Errors
    /// The spool file could not be flushed.
    pub async fn finish(mut self) -> anyhow::Result<Spooled> {
        self.file
            .flush()
            .await
            .context("failed to flush the spool file")?;
        let format = MediaFormat::sniff_document_head(&self.head, self.has_hwp_signature);
        let longest_px = if format.is_image() {
            foundation_media_originals::dimensions(&self.head)
                .map(|(width, height)| width.max(height))
        } else {
            None
        };
        let sha256 = Sha256Hex::parse(&format!("{:x}", self.hasher.finalize()))
            .context("the spool's digest is not a sha256")?;
        let is_page = format == MediaFormat::Binary;
        Ok(Spooled {
            asks_to_sign_in: is_page && asks_to_sign_in(&String::from_utf8_lossy(&self.head)),
            path: self.path,
            sha256,
            size_bytes: self.size_bytes,
            format,
            shown: MediaFormat::sniff(&self.head).is_some(),
            start: self.head[..self.head.len().min(SPOOL_START_BYTES)].to_vec(),
            oversize: self.size_bytes > self.max_bytes,
            attached: false,
            longest_px,
        })
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Spools a response's body as it arrives ([`Spool`]).
///
/// # Errors
/// The body broke off, or the spool file could not be written.
pub async fn spool_response(
    mut response: reqwest::Response,
    max_bytes: u64,
) -> anyhow::Result<Spooled> {
    let mut spool = Spool::create(max_bytes)?;
    let attached = response
        .headers()
        .contains_key(reqwest::header::CONTENT_DISPOSITION);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| anyhow::Error::new(error.without_url()).context("the file body failed"))?
    {
        spool.push(&chunk).await?;
    }
    let mut spooled = spool.finish().await?;
    spooled.attached = attached;
    Ok(spooled)
}

/// Stores a spooled file as received under `<prefix>/display/sha256/<hex>.<ext>`, whatever its format,
/// sent from disk (in parts when it is large): an over-cap file is not stored, and a key already there
/// is a dedup with nothing sent.
///
/// # Errors
/// The store refused the HEAD or the write (retried by a later run).
pub async fn store_spooled(
    spooled: &Spooled,
    prefix: &ObjectKeyPrefix,
    store: MediaStore<'_>,
) -> anyhow::Result<Stored> {
    if spooled.oversize {
        return Ok(Stored::Oversize);
    }
    let key = content_addressed_key(prefix, &spooled.sha256, spooled.format)
        .context("media object key is invalid")?;
    store_spooled_at(spooled, &key, store).await
}

/// Stores a spooled attachment as received under `<prefix>/received/sha256/<hex>.<ext>`, whatever its format, as
/// [`store_spooled`] stores a served file: what a provider attached is kept, and the edge serves nothing of it.
///
/// # Errors
/// The store refused the HEAD or the write (retried by a later run).
pub async fn store_spooled_received(
    spooled: &Spooled,
    prefix: &ObjectKeyPrefix,
    store: MediaStore<'_>,
) -> anyhow::Result<Stored> {
    if spooled.oversize {
        return Ok(Stored::Oversize);
    }
    let key = source_key(prefix, &spooled.sha256, spooled.format)
        .context("media source key is invalid")?;
    store_spooled_at(spooled, &key, store).await
}

/// Stores a spooled court document under `<prefix>/document/sha256/<hex>.pdf`, as
/// [`store_spooled`] stores a served file: an over-cap file, or a file that is not a PDF, is not stored.
///
/// # Errors
/// The store refused the HEAD or the write (retried by a later run).
// Called by the court auction collector, which is built on unix only.
#[cfg_attr(not(unix), allow(dead_code))]
pub async fn store_spooled_document(
    spooled: &Spooled,
    prefix: &ObjectKeyPrefix,
    store: MediaStore<'_>,
) -> anyhow::Result<Stored> {
    if spooled.oversize {
        return Ok(Stored::Oversize);
    }
    if !spooled.shown || spooled.format != MediaFormat::Pdf {
        return Ok(Stored::UnknownFormat);
    }
    let key = document_key(prefix, &spooled.sha256).context("document object key is invalid")?;
    store_spooled_at(spooled, &key, store).await
}

async fn store_spooled_at(
    spooled: &Spooled,
    key: &ObjectKey,
    store: MediaStore<'_>,
) -> anyhow::Result<Stored> {
    let media = StoredMedia {
        sha256: spooled.sha256.as_str().to_owned(),
        media_format: spooled.format.extension().to_owned(),
        size_bytes: spooled.size_bytes,
        longest_px: spooled.longest_px,
        source: None,
    };
    if store
        .head
        .read_object_sha256(key.as_str())
        .await
        .context("media head failed")?
        .is_some()
    {
        return Ok(Stored::Deduplicated(media));
    }
    let body = ByteStream::read_from()
        .path(&spooled.path)
        .build()
        .await
        .context("failed to open the spool file")?;
    match store
        .stream
        .put_streaming_object(StreamingPutObjectRequest {
            key: key.as_str().to_owned(),
            content_type: spooled.format.content_type().to_owned(),
            // Never changes once stored (the key is its content hash): the edge's one cache policy.
            cache_control: parcel_media()?.cache_control.as_str().to_owned(),
            size_bytes: spooled.size_bytes,
            body,
            write_mode: ObjectWriteMode::CreateOnly,
            sha256: Some(spooled.sha256.as_str().to_owned()),
        })
        .await
    {
        Ok(()) => Ok(Stored::New(media)),
        // A concurrent run stored the same content first: identical bytes, so it is a dedup.
        Err(PublishError::ObjectAlreadyExists { .. }) => Ok(Stored::Deduplicated(media)),
        Err(error) => Err(error).context("media streaming put failed"),
    }
}

/// Stores a spooled photo-source file as [`store_bytes`] stores one in hand, without holding it:
/// an over-cap file or a format [`MediaFormat::sniff`] does not name is not stored, a format every
/// screen reads is sent from disk ([`store_spooled`]). Only a raster no screen reads (BMP, TIFF) is
/// read back, since its display master is made from its pixels.
///
/// Every source that fetches media over HTTP stores through here ([`spool_response`] first):
/// holding each response whole, and a copy of it for the put, is what a photo source's memory was
/// bounded by (Onbid: up to `max_file_bytes` 134 MB, six at a time).
///
/// # Errors
/// The store refused the HEAD or the write (retried by a later run), or the spool could not be read.
pub async fn store_spooled_shown(
    spooled: &Spooled,
    prefix: &ObjectKeyPrefix,
    store: MediaStore<'_>,
) -> anyhow::Result<Stored> {
    if spooled.oversize {
        return Ok(Stored::Oversize);
    }
    if !spooled.shown {
        return Ok(Stored::UnknownFormat);
    }
    if spooled.format.is_served() {
        return store_spooled(spooled, prefix, store).await;
    }
    let bytes = tokio::fs::read(&spooled.path)
        .await
        .context("failed to read the spool file")?;
    store_bytes(&bytes, prefix, store.head, u64::MAX).await
}

/// Stores a file as received under `<prefix>/display/sha256/<hex>.<ext>`.
async fn store_served(
    bytes: &[u8],
    format: MediaFormat,
    prefix: &ObjectKeyPrefix,
    storage: &dyn ObjectStorageService,
) -> anyhow::Result<Stored> {
    let hash = Sha256Hex::of(bytes);
    let key =
        content_addressed_key(prefix, &hash, format).context("media object key is invalid")?;
    let media = StoredMedia {
        sha256: hash.as_str().to_owned(),
        media_format: format.extension().to_owned(),
        size_bytes: bytes.len() as u64,
        longest_px: foundation_media_originals::dimensions(bytes)
            .map(|(width, height)| width.max(height)),
        source: None,
    };
    Ok(
        if put_once(storage, &key, bytes.to_vec(), format, &hash).await? {
            Stored::New(media)
        } else {
            Stored::Deduplicated(media)
        },
    )
}

/// Stores a PDF found fit for anyone to open once, under `<prefix>/document/sha256/<hex>.pdf`: the edge serves every
/// file there. `sha256` is the name its checker gave it.
///
/// # Errors
/// The bytes are not the PDF `sha256` names, or the store refused the HEAD or the write.
pub async fn store_document(
    sha256: &str,
    bytes: Vec<u8>,
    prefix: &ObjectKeyPrefix,
    storage: &dyn ObjectStorageService,
) -> anyhow::Result<()> {
    let hash = Sha256Hex::of(&bytes);
    ensure!(
        hash.as_str() == sha256 && MediaFormat::sniff(&bytes) == Some(MediaFormat::Pdf),
        "the document {sha256} is not the file it names"
    );
    let key = document_key(prefix, &hash).context("document object key is invalid")?;
    put_once(storage, &key, bytes, MediaFormat::Pdf, &hash).await?;
    Ok(())
}

/// Writes `body` once at its content key; `false` when the key was already there (the same bytes).
pub async fn put_once(
    storage: &dyn ObjectStorageService,
    key: &ObjectKey,
    body: Vec<u8>,
    format: MediaFormat,
    hash: &Sha256Hex,
) -> anyhow::Result<bool> {
    put_once_as(storage, key, body, format.content_type(), hash).await
}

/// [`put_once`] of what is made from a file and is none of the media formats, told as `content_type`.
pub async fn put_once_as(
    storage: &dyn ObjectStorageService,
    key: &ObjectKey,
    body: Vec<u8>,
    content_type: &str,
    hash: &Sha256Hex,
) -> anyhow::Result<bool> {
    // The key is the content hash: if it exists, the stored bytes are identical, so skip the write.
    if storage
        .read_object_sha256(key.as_str())
        .await
        .context("media head failed")?
        .is_some()
    {
        return Ok(false);
    }
    match storage
        .put_object(PutObjectRequest {
            key: key.as_str().to_owned(),
            body,
            content_type: content_type.to_owned(),
            // Never changes once stored (the key is its content hash): the edge's one cache policy.
            cache_control: parcel_media()?.cache_control.as_str().to_owned(),
            write_mode: ObjectWriteMode::CreateOnly,
            sha256: Some(hash.as_str().to_owned()),
        })
        .await
    {
        Ok(()) => Ok(true),
        // A concurrent run stored the same content first: identical bytes, so it is a dedup, not a fault.
        Err(PublishError::ObjectAlreadyExists { .. }) => Ok(false),
        Err(error) => Err(error).context("media put_object failed"),
    }
}

#[cfg(test)]
mod tests {
    use foundation_outbox::object_storage::FileObjectStorage;
    use foundation_shared_kernel::{
        content_addressed_key, MediaFormat, ObjectKeyPrefix, Sha256Hex,
    };

    use super::{store_spooled, store_spooled_shown, MediaStore, Spool, Stored};
    use foundation_outbox::ObjectStorageService;

    fn pattern(length: usize) -> Vec<u8> {
        (0..length)
            .map(|at| u8::try_from(at % 251).unwrap_or(0))
            .collect()
    }

    #[tokio::test]
    async fn a_file_is_hashed_as_it_arrives_sent_from_disk_once_and_found_the_next_time(
    ) -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let storage = FileObjectStorage::new(root.path())?;
        let store = MediaStore {
            head: &storage,
            stream: &storage,
        };
        let prefix = ObjectKeyPrefix::parse("media")?;
        let mut body = b"%PDF-1.7\n".to_vec();
        body.extend(pattern(3 * 1024 * 1024));
        let mut spool = Spool::create(u64::MAX)?;
        for chunk in body.chunks(7_777) {
            spool.push(chunk).await?;
        }
        let spooled = spool.finish().await?;
        assert_eq!(spooled.sha256, Sha256Hex::of(&body));
        assert_eq!(spooled.size_bytes, body.len() as u64);
        assert_eq!(spooled.format, MediaFormat::Pdf);
        assert!(matches!(
            store_spooled(&spooled, &prefix, store).await?,
            Stored::New(_)
        ));
        let key = content_addressed_key(&prefix, &spooled.sha256, MediaFormat::Pdf)?;
        assert_eq!(storage.read_object_bytes(key.as_str()).await?, body);
        assert!(matches!(
            store_spooled(&spooled, &prefix, store).await?,
            Stored::Deduplicated(_)
        ));
        Ok(())
    }

    #[tokio::test]
    async fn past_the_cap_a_file_is_hashed_and_counted_not_kept_or_stored() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let storage = FileObjectStorage::new(root.path())?;
        let store = MediaStore {
            head: &storage,
            stream: &storage,
        };
        let body = pattern(10_000);
        let mut spool = Spool::create(1_000)?;
        for chunk in body.chunks(999) {
            spool.push(chunk).await?;
        }
        let spooled = spool.finish().await?;
        assert!(spooled.oversize);
        assert_eq!(spooled.sha256, Sha256Hex::of(&body));
        assert_eq!(spooled.size_bytes, 10_000);
        assert_eq!(std::fs::metadata(&*spooled.path)?.len(), 1_000);
        let prefix = ObjectKeyPrefix::parse("media")?;
        assert!(matches!(
            store_spooled(&spooled, &prefix, store).await?,
            Stored::Oversize
        ));
        Ok(())
    }

    #[tokio::test]
    async fn an_hwp_container_is_named_by_a_signature_past_its_head_even_split_across_chunks(
    ) -> anyhow::Result<()> {
        let mut body = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        body.extend(vec![0; 2 * 1024 * 1024]);
        let at = body.len();
        body.extend_from_slice(MediaFormat::HWP_SIGNATURE);
        body.extend(vec![0; 100]);
        let mut spool = Spool::create(u64::MAX)?;
        // The signature arrives in three pieces, the middle one shorter than it.
        spool.push(&body[..at + 3]).await?;
        spool.push(&body[at + 3..at + 9]).await?;
        spool.push(&body[at + 9..]).await?;
        let spooled = spool.finish().await?;
        assert_eq!(spooled.format, MediaFormat::Hwp);
        assert_eq!(MediaFormat::sniff_document(&body), MediaFormat::Hwp);
        Ok(())
    }

    #[tokio::test]
    async fn a_photo_source_stores_from_disk_only_what_a_screen_can_show() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let storage = FileObjectStorage::new(root.path())?;
        let store = MediaStore::of(&storage);
        let prefix = ObjectKeyPrefix::parse("media")?;
        // A page in place of the file (an expired link, a CAPTCHA): not stored, and its start is
        // kept for the caller that reads what it says.
        let mut page = b"<html>synthetic notice</html>".to_vec();
        page.extend(pattern(10_000));
        let mut spool = Spool::create(u64::MAX)?;
        spool.push(&page).await?;
        let spooled = spool.finish().await?;
        assert!(!spooled.shown);
        assert_eq!(spooled.start, page[..4096]);
        assert!(matches!(
            store_spooled_shown(&spooled, &prefix, store).await?,
            Stored::UnknownFormat
        ));
        // A format a screen reads is sent from disk under its content key, once.
        let mut body = b"%PDF-1.7\n".to_vec();
        body.extend(pattern(2 * 1024 * 1024));
        let mut spool = Spool::create(u64::MAX)?;
        for chunk in body.chunks(50_000) {
            spool.push(chunk).await?;
        }
        let spooled = spool.finish().await?;
        assert!(spooled.shown);
        assert!(matches!(
            store_spooled_shown(&spooled, &prefix, store).await?,
            Stored::New(_)
        ));
        let key = content_addressed_key(&prefix, &spooled.sha256, MediaFormat::Pdf)?;
        assert_eq!(storage.read_object_bytes(key.as_str()).await?, body);
        assert!(matches!(
            store_spooled_shown(&spooled, &prefix, store).await?,
            Stored::Deduplicated(_)
        ));
        // Past the cap nothing is stored, whatever the format.
        let mut spool = Spool::create(100)?;
        spool.push(&body[..1_000]).await?;
        assert!(matches!(
            store_spooled_shown(&spool.finish().await?, &prefix, store).await?,
            Stored::Oversize
        ));
        Ok(())
    }
}
