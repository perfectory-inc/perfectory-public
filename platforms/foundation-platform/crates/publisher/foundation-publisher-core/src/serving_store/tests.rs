//! What the writer asks of its store, of a bucket that answers as S3 does.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use foundation_outbox::object_storage::{R2KeyNamespace, R2ObjectStorageConfig};
use foundation_serving_files::read::Store as _;
use foundation_serving_files::write::Store as _;
use sha2::{Digest as _, Sha256};
use wiremock::{matchers::any, Mock, MockServer, Request, Respond, ResponseTemplate};

use super::*;

/// When all that lies in the bucket was put there, as S3 says it.
const PUT_AT: &str = "2099-01-02T03:04:05.000Z";

/// What lies in the bucket, by key, and how long each may be kept.
#[derive(Clone, Default)]
struct Bucket(Arc<Mutex<BTreeMap<String, (Vec<u8>, Option<String>)>>>);

fn version(bytes: &[u8]) -> String {
    format!("\"{:x}\"", Sha256::digest(bytes))
}

impl Respond for Bucket {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let header = |name: &str| {
            let value = request.headers.get(name)?;
            value.to_str().ok().map(str::to_owned)
        };
        let key = request.url.path().trim_start_matches("/bucket/").to_owned();
        let mut objects = self.0.lock().unwrap();
        if let Some((_, prefix)) = request.url.query_pairs().find(|(name, _)| name == "prefix") {
            let there = objects.iter().filter(|(key, _)| key.starts_with(&*prefix));
            let listed = there.map(|(key, (bytes, _))| {
                let bytes = bytes.len();
                format!("<Contents><Key>{key}</Key><Size>{bytes}</Size><LastModified>{PUT_AT}</LastModified></Contents>")
            });
            let listed = listed.collect::<String>();
            let page = format!(
                "<ListBucketResult>{listed}<IsTruncated>false</IsTruncated></ListBucketResult>"
            );
            return ResponseTemplate::new(200).set_body_string(page);
        }
        if request.method.as_str() == "DELETE" {
            objects.remove(&key);
            return ResponseTemplate::new(204);
        }
        let there = objects.get(&key).cloned();
        if request.method.as_str() != "PUT" {
            let Some((bytes, _)) = there else {
                let missing = "<Error><Code>NoSuchKey</Code></Error>";
                return ResponseTemplate::new(404).set_body_string(missing);
            };
            let (status, body) = header("range").map_or_else(
                || (200_u16, bytes.clone()),
                |range| {
                    // `bytes=<first>-<last>`, the last one too.
                    let (first, last) = range["bytes=".len()..].split_once('-').unwrap();
                    let part = first.parse::<usize>().unwrap()..=last.parse().unwrap();
                    (206, bytes[part].to_vec())
                },
            );
            return ResponseTemplate::new(status)
                .insert_header("etag", version(&bytes))
                .set_body_bytes(body);
        }
        let there = there.map(|(bytes, _)| version(&bytes));
        let another = header("if-match").is_some_and(|held| there.as_ref() != Some(&held));
        if another || (header("if-none-match").is_some() && there.is_some()) {
            let refused = "<Error><Code>PreconditionFailed</Code></Error>";
            return ResponseTemplate::new(412).set_body_string(refused);
        }
        let put = version(&request.body);
        objects.insert(key, (request.body.clone(), header("cache-control")));
        ResponseTemplate::new(200).insert_header("etag", put)
    }
}

/// An empty bucket, and the store on it.
async fn open() -> (MockServer, Bucket, ServingStore) {
    let (server, bucket) = (MockServer::start().await, Bucket::default());
    Mock::given(any())
        .respond_with(bucket.clone())
        .mount(&server)
        .await;
    let storage = R2ObjectStorage::from_config(R2ObjectStorageConfig {
        bucket_name: "bucket".to_owned(),
        endpoint: server.uri(),
        region: "auto".to_owned(),
        access_key_id: "local-access".to_owned(),
        secret_access_key: "local-secret".to_owned(),
        session_token: None,
        credential_process: None,
        credential_profile: None,
        namespace: R2KeyNamespace::Production,
    });
    (server, bucket, ServingStore(storage))
}

#[tokio::test]
async fn the_pointer_moves_only_from_the_version_it_was_read_at() {
    let (_server, bucket, store) = open().await;
    assert_eq!(store.pointer().await.unwrap(), None);
    assert!(store.move_pointer("one".into(), None).await.unwrap());
    assert!(
        !store.move_pointer("two".into(), None).await.unwrap(),
        "another run put the first one meanwhile"
    );

    let (bytes, held) = store.pointer().await.unwrap().unwrap();
    assert_eq!(bytes, "one");
    assert!(store
        .move_pointer("three".into(), Some(&held))
        .await
        .unwrap());
    assert!(
        !store
            .move_pointer("four".into(), Some(&held))
            .await
            .unwrap(),
        "it is another version now"
    );
    let there = bucket.0.lock().unwrap()[EDITION_KEY].clone();
    assert_eq!(there, (b"three".to_vec(), Some("no-store".to_owned())));
}

#[tokio::test]
async fn a_file_put_twice_is_the_same_and_one_that_is_not_there_is_an_error() {
    let (_server, bucket, store) = open().await;
    let key = "serving/parcel/files/0a-1";
    for _ in 0..2 {
        store.put(key, "rows".into()).await.unwrap();
    }
    assert_eq!(store.read(key, None).await.unwrap(), "rows");
    let (_, kept) = bucket.0.lock().unwrap()[key].clone();
    assert!(kept.unwrap().contains("immutable"));

    let other = "serving/parcel/files/0b-1";
    assert!(store.read(other, None).await.is_err());
}

#[tokio::test]
async fn a_part_of_a_file_is_read_alone() {
    let (_server, _, store) = open().await;
    let key = "serving/parcel/files/0a-1";
    store.put(key, "the rows".into()).await.unwrap();
    assert_eq!(store.read(key, Some(4..7)).await.unwrap(), "row");
}

#[tokio::test]
async fn a_whole_file_is_put_as_it_lies_on_the_disk() {
    let (_server, bucket, store) = open().await;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("870-396");
    std::fs::write(&path, "tiles").unwrap();

    let key = "serving/map/files/0c-1";
    store.put_file(key, &path).await.unwrap();
    // The client sends a file in frames (`aws-chunked`), which S3 takes off.
    let put = bucket.0.lock().unwrap()[key].0.clone();
    assert!(String::from_utf8(put).unwrap().contains("tiles"));

    let missing = folder.path().join("870-397");
    assert!(store.put_file(key, &missing).await.is_err());
}

#[tokio::test]
async fn what_lies_under_a_prefix_is_listed_with_its_age_and_can_be_taken_away() {
    let (_server, bucket, store) = open().await;
    let (key, other) = ("serving/land/files/0d-1", "work/silver/part-0");
    for key in [key, other] {
        store.put(key, "rows".into()).await.unwrap();
    }
    let since = DateTime::parse_from_rfc3339(PUT_AT).unwrap().to_utc();
    let lying = Lying {
        key: key.to_owned(),
        bytes: 4,
        since,
    };
    assert_eq!(store.lying("serving/").await.unwrap(), [lying]);

    store.remove(key).await.unwrap();
    assert!(bucket.0.lock().unwrap().keys().eq([other]));
}

#[test]
fn an_edition_is_called_by_the_release_of_the_registry_it_is_of() {
    assert_eq!(edition_of(7), "7");
    assert_ne!(edition_of(7), edition_of(8));
}
