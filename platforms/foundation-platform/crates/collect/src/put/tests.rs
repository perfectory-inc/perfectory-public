use async_trait::async_trait;
use foundation_outbox::{object_storage::StreamingObjectRehash, FileObjectStorage};

use super::*;

const KEY: &str = "bronze/source=hubgokr__building_register_main/OPN209912310000000008.zip";
const ZIP: &str = "application/zip";
const BYTES: &[u8] = b"PK\x03\x04provider zip bytes";

/// A streamed upload, as the store was asked for it.
#[derive(Debug, Eq, PartialEq)]
struct Upload {
    content_type: String,
    write_mode: ObjectWriteMode,
    sha256: Option<String>,
    /// Whether the client could send the body again (`SdkBody::try_clone`).
    replayable: bool,
}

/// A store on the disk that keeps how each stream was sent, and may keep no digest beside an object as R2 does of a stream.
struct Store {
    files: FileObjectStorage,
    digests: bool,
    uploads: Mutex<Vec<Upload>>,
    _root: tempfile::TempDir,
}

impl Store {
    fn new() -> anyhow::Result<Self> {
        let root = tempfile::tempdir()?;
        Ok(Self {
            files: FileObjectStorage::new(root.path())?,
            digests: true,
            uploads: Mutex::default(),
            _root: root,
        })
    }

    fn uploads(&self) -> std::sync::MutexGuard<'_, Vec<Upload>> {
        self.uploads.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl ObjectStorageService for Store {
    async fn put_object(&self, request: PutObjectRequest) -> Result<(), PublishError> {
        assert_eq!(request.write_mode, ObjectWriteMode::CreateOnly);
        self.files.put_object(request).await
    }

    async fn read_object_sha256(&self, key: &str) -> Result<Option<String>, PublishError> {
        if self.digests {
            self.files.read_object_sha256(key).await
        } else {
            Ok(None)
        }
    }

    async fn read_object_bytes(&self, key: &str) -> Result<Vec<u8>, PublishError> {
        self.files.read_object_bytes(key).await
    }
}

#[async_trait]
impl ObjectStorageStreamingService for Store {
    async fn put_streaming_object(
        &self,
        request: StreamingPutObjectRequest,
    ) -> Result<(), PublishError> {
        let body = request.body.into_inner();
        self.uploads().push(Upload {
            content_type: request.content_type.clone(),
            write_mode: request.write_mode,
            sha256: request.sha256.clone(),
            replayable: body.try_clone().is_some(),
        });
        let body = ByteStream::new(body);
        self.files
            .put_streaming_object(StreamingPutObjectRequest { body, ..request })
            .await
    }

    async fn read_object_sha256_and_size_by_rehash(
        &self,
        key: &str,
    ) -> Result<Option<StreamingObjectRehash>, PublishError> {
        self.files.read_object_sha256_and_size_by_rehash(key).await
    }

    async fn object_size(&self, key: &str) -> Result<Option<u64>, PublishError> {
        self.files.object_size(key).await
    }
}

fn put(bytes: &[u8], new: bool) -> Put {
    Put {
        sha256: Sha256Hex::of(bytes).into(),
        bytes: bytes.len() as u64,
        new,
    }
}

/// The body of an answer, in the pieces it came in.
fn body(
    pieces: impl IntoIterator<Item = &'static [u8], IntoIter: Send + 'static>,
) -> BoxStream<'static, Result<Bytes, CollectionError>> {
    let pieces = pieces.into_iter();
    stream::iter(pieces.map(|piece| Ok(Bytes::from_static(piece)))).boxed()
}

fn on_disk(dir: &tempfile::TempDir, bytes: &[u8]) -> anyhow::Result<HashedLocalFile> {
    let path = dir.path().join("spooled");
    std::fs::write(&path, bytes)?;
    Ok(HashedLocalFile {
        path,
        checksum_sha256: Sha256Hex::of(bytes).into(),
        size_bytes: bytes.len() as u64,
        owner: None,
    })
}

#[tokio::test]
async fn a_stream_is_hashed_as_it_goes_and_not_received_twice() -> anyhow::Result<()> {
    let store = Store::new()?;
    let (size, pieces) = (BYTES.len() as u64, body([&BYTES[..4], &BYTES[4..]]));
    let first = put_stream(&store, KEY, ZIP, size, pieces).await?;
    assert_eq!(first, put(BYTES, true));
    assert_eq!(store.files.get_object_bytes(KEY)?, BYTES);
    let refused = CollectionError::Infrastructure("the provider was asked again".to_owned());
    let unasked = stream::iter([Err(refused)]).boxed();
    let second = put_stream(&store, KEY, ZIP, size, unasked).await?;
    assert_eq!(second, put(BYTES, false));
    let upload = Upload {
        content_type: ZIP.to_owned(),
        write_mode: ObjectWriteMode::CreateOnly,
        sha256: None,
        replayable: false,
    };
    assert_eq!(*store.uploads(), [upload]);
    Ok(())
}

/// A body the client can send again: a stalled attempt is tried again instead of failing the file.
#[tokio::test]
async fn a_file_on_the_disk_goes_up_replayable_and_stamped() -> anyhow::Result<()> {
    let (store, dir) = (Store::new()?, tempfile::tempdir()?);
    let first = put_file(&store, KEY, ZIP, on_disk(&dir, BYTES)?).await?;
    assert_eq!(first, put(BYTES, true));
    let second = put_file(&store, KEY, ZIP, on_disk(&dir, BYTES)?).await?;
    assert_eq!(second, put(BYTES, false));
    let upload = Upload {
        content_type: ZIP.to_owned(),
        write_mode: ObjectWriteMode::CreateOnly,
        sha256: Some(first.sha256),
        replayable: true,
    };
    assert_eq!(*store.uploads(), [upload]);
    Ok(())
}

#[tokio::test]
async fn a_page_and_an_empty_file_are_put_nowhere() -> anyhow::Result<()> {
    let (store, dir) = (Store::new()?, tempfile::tempdir()?);
    let page: &[u8] = b"  <html>blocked</html>";
    for (content_type, bytes) in [(ZIP, page), ("text/html; charset=UTF-8", BYTES), (ZIP, b"")] {
        let size = bytes.len() as u64;
        let pieces = Some(bytes).filter(|bytes| !bytes.is_empty());
        let streamed = put_stream(&store, KEY, content_type, size, body(pieces)).await;
        let filed = put_file(&store, KEY, content_type, on_disk(&dir, bytes)?).await;
        assert!(streamed.is_err() && filed.is_err(), "{bytes:?}");
    }
    assert!(store.uploads().is_empty());
    Ok(())
}

#[tokio::test]
async fn a_stream_of_another_length_than_announced_fails() -> anyhow::Result<()> {
    let store = Store::new()?;
    let announced = BYTES.len() as u64 + 1;
    let put = put_stream(&store, KEY, ZIP, announced, body([BYTES])).await;
    assert!(put.is_err());
    Ok(())
}

/// Whether or not the store keeps the digest of what it holds.
#[tokio::test]
async fn other_bytes_never_take_the_place_of_a_file() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let other: &'static [u8] = b"PK\x03\x04PROVIDER zip bytes";
    assert_eq!(other.len(), BYTES.len());
    for digests in [true, false] {
        let store = Store {
            digests,
            ..Store::new()?
        };
        let put_these = |bytes: &[u8]| put_bytes(&store, KEY, ZIP, bytes.to_vec());
        assert_eq!(put_these(BYTES).await?, put(BYTES, true));
        assert_eq!(put_these(BYTES).await?, put(BYTES, false));
        assert!(put_these(other).await.is_err());
        let filed = put_file(&store, KEY, ZIP, on_disk(&dir, other)?).await;
        assert!(filed.is_err());
        // A stream already there is not received, so only another length tells it is another.
        let longer = put_stream(&store, KEY, ZIP, 99, body([other])).await;
        assert!(longer.is_err());
        assert_eq!(store.files.get_object_bytes(KEY)?, BYTES);
    }
    Ok(())
}
