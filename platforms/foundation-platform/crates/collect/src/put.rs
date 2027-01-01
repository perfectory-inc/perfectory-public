//! A file goes into Bronze once. When its key is taken, Bronze's own copy is compared with it: the same bytes are the same
//! file, and other bytes are refused, never written over it.

use std::{
    any::Any,
    io,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
    task::{Context, Poll},
};

use anyhow::{ensure, Context as _};
use bytes::Bytes;
use collection_domain::CollectionError;
use foundation_outbox::{
    object_storage::{ByteStream, ObjectWriteMode, PutObjectRequest, StreamingPutObjectRequest},
    ObjectStorageService, ObjectStorageStreamingService, PublishError,
};
use foundation_shared_kernel::Sha256Hex;
use futures_util::{
    stream::{self, BoxStream},
    StreamExt as _,
};
use http_body::Frame;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt as _;

const CACHE_CONTROL: &str = "no-store, max-age=0";
/// How much of a local file is read to tell an HTML error page from a provider file.
const HTML_SNIFF_BYTES: u64 = 512;

/// A file as Bronze holds it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Put {
    pub sha256: String,
    pub bytes: u64,
    /// Bronze did not hold it before.
    pub new: bool,
}

/// A file on the disk whose SHA-256 is known. It goes up from its path, a body the client can open again, so an upload that
/// stalls is tried again and does not cost the download (2026-11-30, an archive lost to one stall of 20 seconds).
pub struct HashedLocalFile {
    /// It must stay in place until it is put.
    pub path: PathBuf,
    /// In lowercase hex.
    pub checksum_sha256: String,
    pub size_bytes: u64,
    /// Held until it is put: a spool file is removed when its last owner drops.
    pub owner: Option<Arc<dyn Any + Send + Sync>>,
}

/// Puts `body` at `key`.
///
/// # Errors
/// Bronze holds other bytes there, or the store refuses.
pub async fn put_bytes<Storage>(
    storage: &Storage,
    key: &str,
    content_type: &str,
    body: Vec<u8>,
) -> anyhow::Result<Put>
where
    Storage: ObjectStorageService + ?Sized,
{
    let (sha256, bytes) = (String::from(Sha256Hex::of(&body)), body.len() as u64);
    // Asked first: a second object at a key is refused only after its body was sent.
    let mut held = storage
        .read_object_sha256(key)
        .await
        .with_context(|| format!("failed to ask for {key}"))?;
    if held.is_none() {
        let put = storage.put_object(PutObjectRequest {
            key: key.to_owned(),
            body,
            content_type: content_type.to_owned(),
            cache_control: CACHE_CONTROL.to_owned(),
            write_mode: ObjectWriteMode::CreateOnly,
            sha256: Some(sha256.clone()),
        });
        match put.await {
            Ok(()) => {
                return Ok(Put {
                    sha256,
                    bytes,
                    new: true,
                })
            }
            // It was put without its digest, as a stream is, or a moment ago.
            Err(PublishError::ObjectAlreadyExists { .. }) => {
                let read = storage
                    .read_object_bytes(key)
                    .await
                    .with_context(|| format!("failed to read {key} back"))?;
                held = Some(Sha256Hex::of(&read).into());
            }
            Err(error) => return Err(error).with_context(|| format!("failed to put {key}")),
        }
    }
    ensure!(
        held.as_ref() == Some(&sha256),
        "Bronze holds other bytes at {key}: sha256 {}, not {sha256}",
        held.unwrap_or_default()
    );
    Ok(Put {
        sha256,
        bytes,
        new: false,
    })
}

/// Puts a file on the disk at `key`.
///
/// # Errors
/// It is empty or a page, Bronze holds other bytes there, or the store refuses.
pub async fn put_file<Storage>(
    storage: &Storage,
    key: &str,
    content_type: &str,
    file: HashedLocalFile,
) -> anyhow::Result<Put>
where
    Storage: ObjectStorageStreamingService + ?Sized,
{
    let opened = || format!("failed to read {}", file.path.display());
    ensure!(file.size_bytes > 0, "the file for {key} is empty");
    let mut head = Vec::new();
    let opening = tokio::fs::File::open(&file.path)
        .await
        .with_context(opened)?;
    opening
        .take(HTML_SNIFF_BYTES)
        .read_to_end(&mut head)
        .await
        .with_context(opened)?;
    ensure!(
        !is_page(content_type, &head),
        "the file for {key} is HTML instead of a provider file"
    );
    let sha256 = file.checksum_sha256;
    if storage.object_size(key).await?.is_none() {
        // Its path and no open handle: the client opens it again for each attempt.
        let body = ByteStream::read_from()
            .path(&file.path)
            .build()
            .await
            .with_context(opened)?;
        let named = Some(sha256.clone());
        if create(storage, key, content_type, file.size_bytes, body, named).await? {
            return Ok(Put {
                sha256,
                bytes: file.size_bytes,
                new: true,
            });
        }
    }
    let held = held(storage, key, file.size_bytes).await?;
    ensure!(
        held.sha256 == sha256,
        "Bronze holds other bytes at {key}: sha256 {}, not {sha256}",
        held.sha256
    );
    Ok(held)
}

/// Puts a body the provider announces `bytes` of at `key`, hashed as it goes. One already there is not received again.
///
/// # Errors
/// The body is empty, a page or not as long as announced, Bronze holds a file of another size there, or the store refuses.
pub async fn put_stream<Storage>(
    storage: &Storage,
    key: &str,
    content_type: &str,
    bytes: u64,
    mut body: BoxStream<'static, Result<Bytes, CollectionError>>,
) -> anyhow::Result<Put>
where
    Storage: ObjectStorageStreamingService + ?Sized,
{
    if storage.object_size(key).await?.is_some() {
        // Bronze's own copy is read next, minutes for a large one: the provider need not wait on it.
        drop(body);
        return held(storage, key, bytes).await;
    }
    let first = body
        .next()
        .await
        .with_context(|| format!("the body for {key} is empty"))?
        .with_context(|| format!("failed to receive the first bytes for {key}"))?;
    ensure!(
        !is_page(content_type, &first),
        "the provider returned HTML instead of the file for {key}"
    );
    let sent = Arc::new(Mutex::new((Sha256::new(), 0_u64)));
    let going = Arc::clone(&sent);
    let frames = stream::once(async move { Ok(first) })
        .chain(body)
        .map(move |chunk| {
            let chunk = chunk.map_err(|error| io::Error::other(error.to_string()))?;
            let mut sent = going.lock().unwrap_or_else(PoisonError::into_inner);
            sent.0.update(&chunk);
            sent.1 += chunk.len() as u64;
            Ok(Frame::data(chunk))
        });
    let upload = ByteStream::from_body_1_x(Upload(Mutex::new(frames.boxed())));
    // Its digest is known only once it is up, so the object carries none.
    if !create(storage, key, content_type, bytes, upload, None).await? {
        return held(storage, key, bytes).await;
    }
    let sent = sent.lock().unwrap_or_else(PoisonError::into_inner);
    ensure!(
        sent.1 == bytes,
        "{key} was received as {} bytes, the provider announced {bytes}",
        sent.1
    );
    Ok(Put {
        sha256: format!("{:x}", sent.0.clone().finalize()),
        bytes,
        new: true,
    })
}

/// Whether the object was made: not, when its key was taken since it was asked for.
async fn create<Storage>(
    storage: &Storage,
    key: &str,
    content_type: &str,
    size_bytes: u64,
    body: ByteStream,
    sha256: Option<String>,
) -> anyhow::Result<bool>
where
    Storage: ObjectStorageStreamingService + ?Sized,
{
    let put = storage.put_streaming_object(StreamingPutObjectRequest {
        key: key.to_owned(),
        content_type: content_type.to_owned(),
        cache_control: CACHE_CONTROL.to_owned(),
        size_bytes,
        body,
        write_mode: ObjectWriteMode::CreateOnly,
        sha256,
    });
    match put.await {
        Ok(()) => Ok(true),
        Err(PublishError::ObjectAlreadyExists { .. }) => Ok(false),
        Err(error) => Err(error).with_context(|| format!("failed to put {key}")),
    }
}

/// The file Bronze holds at `key`, read back, when it is one of `bytes`.
async fn held<Storage>(storage: &Storage, key: &str, bytes: u64) -> anyhow::Result<Put>
where
    Storage: ObjectStorageStreamingService + ?Sized,
{
    let held = storage
        .read_object_sha256_and_size_by_rehash(key)
        .await
        .with_context(|| format!("failed to read {key} back"))?
        .with_context(|| format!("{key} was there, and is not"))?;
    ensure!(
        held.size_bytes == bytes,
        "Bronze holds {} bytes at {key}, the provider announces {bytes}",
        held.size_bytes
    );
    Ok(Put {
        sha256: held.checksum_sha256,
        bytes,
        new: false,
    })
}

type Frames = BoxStream<'static, Result<Frame<Bytes>, io::Error>>;

/// The body of an upload, which the client wants to be `Sync`.
struct Upload(Mutex<Frames>);

impl http_body::Body for Upload {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        let frames = self.get_mut().0.get_mut();
        frames
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .poll_next(cx)
    }
}

/// Whether a body that starts with `head` is a web page.
#[must_use]
pub fn is_page(content_type: &str, head: &[u8]) -> bool {
    let content_type = content_type.to_ascii_lowercase();
    content_type.contains("text/html")
        || content_type.contains("application/xhtml")
        || head.trim_ascii_start().starts_with(b"<")
}

#[cfg(test)]
mod tests;
