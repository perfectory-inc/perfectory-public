use std::{
    collections::BTreeMap,
    io::{Cursor, Write},
    sync::{Mutex, MutexGuard},
};

use async_trait::async_trait;
use chrono::Utc;
use collection_domain::SourcePayloadFormat;
use foundation_outbox::{
    object_storage::{
        ObjectWriteMode, PutObjectRequest, StreamingObjectRehash, StreamingPutObjectRequest,
    },
    ObjectStorageService, ObjectStorageStreamingService, PublishError,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};
use zip::{write::SimpleFileOptions, ZipWriter};

use crate::recording_ledger::RecordingLedger;

use super::{
    commit_staged_replay_to_bronze, stream_replay_request_directly_to_bronze,
    stream_replay_request_to_landing, validate_landing_payload, LandingPayload,
    ProviderAcquisitionBronzeCommitConfig, ProviderAcquisitionReplayRequest, StagedReplayObject,
};

#[test]
fn rejects_empty_landing_payload() {
    let payload = LandingPayload {
        object_key:
            "landing/provider=vworldkr/acquisition=raon_kupload_browser/job_id=job-001/file.zip"
                .to_owned(),
        bytes: Vec::new(),
    };

    let error = validate_landing_payload(&payload).expect_err("empty payload");

    assert!(error.to_string().contains("empty"));
}

#[test]
fn rejects_provider_html_landing_payload() {
    let payload = LandingPayload {
        object_key:
            "landing/provider=vworldkr/acquisition=raon_kupload_browser/job_id=job-001/file.zip"
                .to_owned(),
        bytes: b"<html><body>error</body></html>".to_vec(),
    };

    let error = validate_landing_payload(&payload).expect_err("html payload");

    assert!(error.to_string().contains("provider HTML"));
}

#[test]
fn accepts_zip_like_payload() {
    let payload = LandingPayload {
        object_key:
            "landing/provider=vworldkr/acquisition=raon_kupload_browser/job_id=job-001/file.zip"
                .to_owned(),
        bytes: vec![0x50, 0x4b, 0x03, 0x04, 1, 2, 3],
    };

    validate_landing_payload(&payload).expect("valid zip-like payload");
}

#[tokio::test]
async fn streams_private_replay_request_to_landing_without_leaking_secrets() {
    let server = MockServer::start().await;
    let zip_bytes = zip_with_entry("data.csv", b"provider,data\n1,ok\n");
    Mock::given(method("POST"))
        .and(path("/vwDnMng/raonkupload/handler/raonkhandler.jsp"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/zip")
                .set_body_bytes(zip_bytes.clone()),
        )
        .mount(&server)
        .await;
    let storage = RecordingObjectStorage::default();
    let request = ProviderAcquisitionReplayRequest {
        schema_version: "foundation-platform.provider_acquisition_replay_request.v1".to_owned(),
        landing_object_key:
            "landing/provider=vworldkr/acquisition=raon_kupload_browser/job_id=job-001/file.zip"
                .to_owned(),
        replay_url: format!(
            "{}/vwDnMng/raonkupload/handler/raonkhandler.jsp",
            server.uri()
        ),
        method: "POST".to_owned(),
        request_content_type: "application/x-www-form-urlencoded".to_owned(),
        post_data: "k00=secret-payload".to_owned(),
        provider_declared_size_bytes: Some(zip_bytes.len() as u64),
        expected_size_bytes: None,
        cookie_header: Some("JSESSIONID=secret-cookie".to_owned()),
        user_agent: Some("foundation-platform-test".to_owned()),
        referer_url: Some(format!("{}/vwDnMng/test-page", server.uri())),
    };

    let report = stream_replay_request_to_landing(&storage, &request, &reqwest::Client::new())
        .await
        .expect("replay should stream to landing storage");

    let writes = storage.streaming_writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].body, zip_bytes);
    assert_eq!(writes[0].key, request.landing_object_key);
    assert_eq!(writes[0].write_mode, ObjectWriteMode::CreateOnly);
    assert_eq!(writes[0].size_bytes, zip_bytes.len() as u64);
    assert_eq!(report.checksum_sha256, sha256_hex(&writes[0].body));
    assert_eq!(
        report.provider_declared_size_bytes,
        Some(zip_bytes.len() as u64)
    );
    assert_eq!(report.validation_status, "landed");
    let public_report = serde_json::to_string(&report).expect("serialize report");
    assert!(!public_report.contains("secret-payload"));
    assert!(!public_report.contains("secret-cookie"));
}

#[tokio::test]
async fn streams_provider_filedown_get_replay_request_to_landing() {
    let server = MockServer::start().await;
    let zip_bytes = zip_with_entry("data.csv", b"provider,data\n1,ok\n");
    Mock::given(method("GET"))
        .and(path("/vwDnMng/raonkupload/handler/raonkhandler.jsp"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/zip")
                .set_body_bytes(zip_bytes.clone()),
        )
        .mount(&server)
        .await;
    let storage = RecordingObjectStorage::default();
    let request = ProviderAcquisitionReplayRequest {
        schema_version: "foundation-platform.provider_acquisition_replay_request.v1".to_owned(),
        landing_object_key:
            "landing/provider=vworldkr/acquisition=raon_kupload_browser/job_id=job-001/file.zip"
                .to_owned(),
        replay_url: format!(
            "{}/vwDnMng/raonkupload/handler/raonkhandler.jsp?k00=secret-payload",
            server.uri()
        ),
        method: "GET".to_owned(),
        request_content_type: String::new(),
        post_data: String::new(),
        provider_declared_size_bytes: Some(zip_bytes.len() as u64),
        expected_size_bytes: None,
        cookie_header: Some("JSESSIONID=secret-cookie".to_owned()),
        user_agent: Some("foundation-platform-test".to_owned()),
        referer_url: Some(format!("{}/dtmk/downloadDtnaResourceFile.do", server.uri())),
    };

    let report = stream_replay_request_to_landing(&storage, &request, &reqwest::Client::new())
        .await
        .expect("GET replay should stream to landing storage");

    let writes = storage.streaming_writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].body, zip_bytes);
    assert_eq!(writes[0].key, request.landing_object_key);
    assert_eq!(report.size_bytes, zip_bytes.len() as u64);
}

#[tokio::test]
async fn rejects_replay_body_that_is_much_smaller_than_provider_declared_size() {
    let server = MockServer::start().await;
    let tiny_zip = zip_with_entry("data.csv", b"tiny");
    Mock::given(method("POST"))
        .and(path("/vwDnMng/raonkupload/handler/raonkhandler.jsp"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/zip")
                .set_body_bytes(tiny_zip),
        )
        .mount(&server)
        .await;
    let storage = RecordingObjectStorage::default();
    let request = ProviderAcquisitionReplayRequest {
        schema_version: "foundation-platform.provider_acquisition_replay_request.v1".to_owned(),
        landing_object_key:
            "landing/provider=vworldkr/acquisition=raon_kupload_browser/job_id=job-001/file.zip"
                .to_owned(),
        replay_url: format!(
            "{}/vwDnMng/raonkupload/handler/raonkhandler.jsp",
            server.uri()
        ),
        method: "POST".to_owned(),
        request_content_type: "application/x-www-form-urlencoded".to_owned(),
        post_data: "k00=secret-payload".to_owned(),
        provider_declared_size_bytes: Some(525_053_918),
        expected_size_bytes: None,
        cookie_header: None,
        user_agent: None,
        referer_url: None,
    };

    let error = stream_replay_request_to_landing(&storage, &request, &reqwest::Client::new())
        .await
        .expect_err("tiny RAON wrapper must not be landed as the provider file");

    assert!(
        error.to_string().contains("provider-declared size"),
        "error should name provider-declared size mismatch: {error}"
    );
    assert!(storage.streaming_writes().is_empty());
}

#[tokio::test]
async fn rejects_html_replay_response_before_landing_write() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/vwDnMng/raonkupload/handler/raonkhandler.jsp"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/html")
                .set_body_string("<html>expired</html>"),
        )
        .mount(&server)
        .await;
    let storage = RecordingObjectStorage::default();
    let request = ProviderAcquisitionReplayRequest {
        schema_version: "foundation-platform.provider_acquisition_replay_request.v1".to_owned(),
        landing_object_key:
            "landing/provider=vworldkr/acquisition=raon_kupload_browser/job_id=job-001/file.zip"
                .to_owned(),
        replay_url: format!(
            "{}/vwDnMng/raonkupload/handler/raonkhandler.jsp",
            server.uri()
        ),
        method: "POST".to_owned(),
        request_content_type: "application/x-www-form-urlencoded".to_owned(),
        post_data: "k00=secret-payload".to_owned(),
        provider_declared_size_bytes: Some(20),
        expected_size_bytes: None,
        cookie_header: None,
        user_agent: None,
        referer_url: None,
    };

    let error = stream_replay_request_to_landing(&storage, &request, &reqwest::Client::new())
        .await
        .expect_err("provider HTML must not be landed");

    assert!(
        error.to_string().contains("provider HTML"),
        "error should name provider HTML: {error}"
    );
    assert!(storage.streaming_writes().is_empty());
}

#[tokio::test]
async fn rejects_zip_replay_that_contains_provider_html_entry_without_size_hint() {
    let server = MockServer::start().await;
    let wrapper_zip = zip_with_entry(
        "SYNTHETIC_SINGLE_20991231.zip",
        b"<!DOCTYPE html><html></html>",
    );
    Mock::given(method("POST"))
        .and(path("/vwDnMng/raonkupload/handler/raonkhandler.jsp"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/zip")
                .set_body_bytes(wrapper_zip),
        )
        .mount(&server)
        .await;
    let storage = RecordingObjectStorage::default();
    let request = ProviderAcquisitionReplayRequest {
        schema_version: "foundation-platform.provider_acquisition_replay_request.v1".to_owned(),
        landing_object_key:
            "landing/provider=vworldkr/acquisition=raon_kupload_browser/job_id=job-001/file.zip"
                .to_owned(),
        replay_url: format!(
            "{}/vwDnMng/raonkupload/handler/raonkhandler.jsp",
            server.uri()
        ),
        method: "POST".to_owned(),
        request_content_type: "application/x-www-form-urlencoded".to_owned(),
        post_data: "k00=secret-payload".to_owned(),
        provider_declared_size_bytes: None,
        expected_size_bytes: None,
        cookie_header: None,
        user_agent: None,
        referer_url: None,
    };

    let error = stream_replay_request_to_landing(&storage, &request, &reqwest::Client::new())
        .await
        .expect_err("ZIP wrapper with provider HTML must not be landed");

    assert!(
        error.to_string().contains("provider HTML inside ZIP"),
        "error should name nested provider HTML: {error}"
    );
    assert!(storage.streaming_writes().is_empty());
}

#[test]
fn bronze_commit_config_requires_explicit_source_slug_when_enabled() {
    let lookup = lookup_from([]);

    let error = ProviderAcquisitionBronzeCommitConfig::from_lookup(true, &lookup)
        .expect_err("Bronze commit must not infer source_slug from a landing key");

    assert!(
        error
            .to_string()
            .contains(foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_SOURCE_SLUG),
        "error should name the missing explicit source slug: {error}"
    );
}

#[tokio::test]
async fn commits_staged_replay_to_bronze_from_explicit_metadata() {
    let temp_dir = std::env::temp_dir().join(format!("provider-acquisition-{}", Uuid::new_v4()));
    tokio::fs::create_dir_all(&temp_dir)
        .await
        .expect("create temp dir");
    let staged_path = temp_dir.join("replay.zip");
    let body = b"PK\x03\x04provider zip bytes".to_vec();
    tokio::fs::write(&staged_path, &body)
        .await
        .expect("write staged body");
    let staged = StagedReplayObject {
        path: staged_path.clone(),
        size_bytes: body.len() as u64,
        checksum_sha256: sha256_hex(&body),
    };
    let config = sample_bronze_commit_config();
    let storage = RecordingObjectStorage::default();
    let uow = RecordingLedger::default();

    let outcome = commit_staged_replay_to_bronze(
        &storage,
        &uow,
        &config,
        &staged,
        "application/octet-stream",
        Utc::now(),
    )
    .await
    .expect("staged replay should commit through BronzeCommitter");

    assert_eq!(
        outcome.object_key,
        "bronze/source=vworldkr__parcel/20991231DS99991-9002.zip"
    );
    assert_eq!(outcome.size_bytes, body.len() as u64);
    assert_eq!(outcome.checksum_sha256, sha256_hex(&body));

    let writes = storage.streaming_writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(
        writes[0].key,
        "bronze/source=vworldkr__parcel/20991231DS99991-9002.zip"
    );
    assert_eq!(writes[0].body, body);
    assert_eq!(writes[0].write_mode, ObjectWriteMode::CreateOnly);

    let recorded = uow.objects().expect("the ledger");
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        recorded[0].object_key.as_str(),
        "bronze/source=vworldkr__parcel/20991231DS99991-9002.zip"
    );
    assert_eq!(
        recorded[0].provider_file_id.as_deref(),
        Some("20991231DS99991-9002")
    );
    assert_eq!(recorded[0].provider_file_name.as_deref(), Some("9002.zip"));
    assert_eq!(recorded[0].checksum_sha256, sha256_hex(&writes[0].body));
    assert_eq!(recorded[0].size_bytes, body.len() as u64);
    assert_eq!(
        recorded[0].source_identity_key,
        "provider_file_id=20991231DS99991-9002"
    );
    assert_eq!(
        recorded[0].source_partition_key.as_deref(),
        Some("operation=parcel/provider_file_id=20991231DS99991-9002")
    );
    let sources = uow.sources().expect("the ledger");
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].payload_format, SourcePayloadFormat::Zip);

    tokio::fs::remove_file(staged_path)
        .await
        .expect("remove staged body");
    tokio::fs::remove_dir(temp_dir)
        .await
        .expect("remove temp dir");
}

#[test]
fn bronze_key_form_is_read_from_the_environment_and_unknown_forms_are_refused() {
    let required = [
        (
            foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_SOURCE_SLUG,
            "vworldkr__parcel",
        ),
        (
            foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_SOURCE_NAME,
            "parcel",
        ),
        (
            foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_PROVIDER,
            "vworld.kr",
        ),
        (
            foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_DATASET_NAME,
            "parcel",
        ),
        (
            foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_OPERATION,
            "parcel",
        ),
        (
            foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_PROVIDER_FILE_ID,
            "20991231DS99991-9002",
        ),
        (
            foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_PROVIDER_FILE_NAME,
            "9002.zip",
        ),
    ];
    let with_key = |value: &'static str| {
        let mut entries = required.to_vec();
        entries.push((
            foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_BRONZE_KEY,
            value,
        ));
        let values: BTreeMap<&'static str, &'static str> = entries.into_iter().collect();
        move |name: &str| -> anyhow::Result<Option<String>> {
            Ok(values.get(name).map(|value| (*value).to_owned()))
        }
    };

    let plain = ProviderAcquisitionBronzeCommitConfig::from_lookup(true, &lookup_from(required))
        .expect("plain config")
        .expect("enabled");
    assert!(
        !plain.content_addressed,
        "the default key is the provider-file key"
    );
    let content =
        ProviderAcquisitionBronzeCommitConfig::from_lookup(true, &with_key("content_addressed"))
            .expect("content-addressed config")
            .expect("enabled");
    assert!(content.content_addressed);
    let error = ProviderAcquisitionBronzeCommitConfig::from_lookup(true, &with_key("checksum"))
        .expect_err("an unknown key form is refused, not read as the default");
    assert!(error.to_string().contains("content_addressed"), "{error}");
}

async fn staged_fixture(body: &[u8]) -> (std::path::PathBuf, StagedReplayObject) {
    let temp_dir = std::env::temp_dir().join(format!("provider-acquisition-{}", Uuid::new_v4()));
    tokio::fs::create_dir_all(&temp_dir)
        .await
        .expect("create temp dir");
    let staged_path = temp_dir.join("replay.zip");
    tokio::fs::write(&staged_path, body)
        .await
        .expect("write staged body");
    let staged = StagedReplayObject {
        path: staged_path,
        size_bytes: body.len() as u64,
        checksum_sha256: sha256_hex(body),
    };
    (temp_dir, staged)
}

#[tokio::test]
async fn a_content_addressed_commit_names_the_staged_bytes_in_its_key() {
    let body = b"PK\x03\x04provider zip bytes".to_vec();
    let (temp_dir, staged) = staged_fixture(&body).await;
    let config = ProviderAcquisitionBronzeCommitConfig {
        content_addressed: true,
        ..sample_bronze_commit_config()
    };
    let storage = RecordingObjectStorage::default();
    let uow = RecordingLedger::default();

    let outcome = commit_staged_replay_to_bronze(
        &storage,
        &uow,
        &config,
        &staged,
        "application/zip",
        Utc::now(),
    )
    .await
    .expect("staged replay should commit under its content key");

    let expected = format!(
        "bronze/source=vworldkr__parcel/20991231DS99991-9002--sha256-{}.zip",
        sha256_hex(&body)
    );
    assert_eq!(outcome.object_key, expected);
    let writes = storage.streaming_writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].key, expected);
    assert_eq!(writes[0].body, body);
    assert_eq!(writes[0].write_mode, ObjectWriteMode::CreateOnly);
    let recorded = uow.objects().expect("the ledger");
    assert_eq!(recorded[0].object_key.as_str(), expected);
    assert_eq!(
        recorded[0].source_partition_key.as_deref(),
        Some("operation=parcel/provider_file_id=20991231DS99991-9002"),
        "the partition the daily sweep's held check reads is the same as for a plain key"
    );
    tokio::fs::remove_dir_all(temp_dir)
        .await
        .expect("remove temp dir");
}

#[tokio::test]
async fn a_rerun_of_the_same_bytes_writes_nothing_and_other_bytes_are_refused() {
    let body = b"PK\x03\x04provider zip bytes".to_vec();
    let (temp_dir, staged) = staged_fixture(&body).await;
    let config = ProviderAcquisitionBronzeCommitConfig {
        content_addressed: true,
        ..sample_bronze_commit_config()
    };

    let same = RecordingObjectStorage {
        held: Some(StreamingObjectRehash {
            checksum_sha256: sha256_hex(&body),
            size_bytes: body.len() as u64,
            observed_e_tag: None,
            observed_last_modified: None,
        }),
        ..RecordingObjectStorage::default()
    };
    let uow = RecordingLedger::default();
    commit_staged_replay_to_bronze(&same, &uow, &config, &staged, "application/zip", Utc::now())
        .await
        .expect("the same bytes under their own key are a rerun");
    assert!(
        same.streaming_writes().is_empty(),
        "nothing is written twice"
    );

    let other = RecordingObjectStorage {
        held: Some(StreamingObjectRehash {
            checksum_sha256: "0".repeat(64),
            size_bytes: 7,
            observed_e_tag: None,
            observed_last_modified: None,
        }),
        ..RecordingObjectStorage::default()
    };
    let error = commit_staged_replay_to_bronze(
        &other,
        &RecordingLedger::default(),
        &config,
        &staged,
        "application/zip",
        Utc::now(),
    )
    .await
    .expect_err("a key naming one checksum cannot hold another");
    assert!(error.to_string().contains("not the"), "{error}");
    assert!(other.streaming_writes().is_empty());
    tokio::fs::remove_dir_all(temp_dir)
        .await
        .expect("remove temp dir");
}

#[tokio::test]
async fn direct_bronze_replay_skips_landing_write_and_records_bronze() {
    let server = MockServer::start().await;
    let zip_bytes = zip_with_entry("data.csv", b"provider,data\n1,ok\n");
    Mock::given(method("POST"))
        .and(path("/vwDnMng/raonkupload/handler/raonkhandler.jsp"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/zip")
                .set_body_bytes(zip_bytes.clone()),
        )
        .mount(&server)
        .await;
    let storage = RecordingObjectStorage::default();
    let uow = RecordingLedger::default();
    let config = sample_bronze_commit_config();
    let request = ProviderAcquisitionReplayRequest {
        schema_version: "foundation-platform.provider_acquisition_replay_request.v1".to_owned(),
        landing_object_key:
            "landing/provider=vworldkr/acquisition=raon_kupload_browser/job_id=job-001/file.zip"
                .to_owned(),
        replay_url: format!(
            "{}/vwDnMng/raonkupload/handler/raonkhandler.jsp",
            server.uri()
        ),
        method: "POST".to_owned(),
        request_content_type: "application/x-www-form-urlencoded".to_owned(),
        post_data: "k00=secret-payload".to_owned(),
        provider_declared_size_bytes: Some(zip_bytes.len() as u64),
        expected_size_bytes: None,
        cookie_header: Some("JSESSIONID=secret-cookie".to_owned()),
        user_agent: Some("foundation-platform-test".to_owned()),
        referer_url: Some(format!("{}/dtmk/downloadDtnaResourceFile.do", server.uri())),
    };

    let report = stream_replay_request_directly_to_bronze(
        &storage,
        &uow,
        &config,
        &request,
        &reqwest::Client::new(),
    )
    .await
    .expect("direct replay should commit to Bronze");

    let writes = storage.streaming_writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(
        writes[0].key,
        "bronze/source=vworldkr__parcel/20991231DS99991-9002.zip"
    );
    assert_eq!(writes[0].write_mode, ObjectWriteMode::CreateOnly);
    assert_eq!(writes[0].body, zip_bytes);
    assert_eq!(report.validation_status, "committed_without_landing");
    assert_eq!(
        report.object_key,
        "bronze/source=vworldkr__parcel/20991231DS99991-9002.zip"
    );
    assert_eq!(
        report.bronze_object_key.as_deref(),
        Some("bronze/source=vworldkr__parcel/20991231DS99991-9002.zip")
    );
    assert_eq!(report.bronze_size_bytes, Some(zip_bytes.len() as u64));
    assert_eq!(
        report.bronze_checksum_sha256.as_deref(),
        Some(sha256_hex(&zip_bytes).as_str())
    );
}

#[derive(Default)]
struct RecordingObjectStorage {
    streaming_writes: Mutex<Vec<StreamingWriteRecord>>,
    /// What a read-back of any key finds (None: nothing there).
    held: Option<StreamingObjectRehash>,
}

impl RecordingObjectStorage {
    fn streaming_writes(&self) -> Vec<StreamingWriteRecord> {
        lock(&self.streaming_writes, "streaming_writes")
            .expect("streaming writes lock")
            .clone()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct StreamingWriteRecord {
    key: String,
    content_type: String,
    write_mode: ObjectWriteMode,
    body: Vec<u8>,
    size_bytes: u64,
}

#[async_trait]
impl ObjectStorageService for RecordingObjectStorage {
    async fn put_object(&self, _request: PutObjectRequest) -> Result<(), PublishError> {
        unreachable!("provider acquisition replay import must use streaming storage")
    }

    async fn read_object_sha256(&self, _key: &str) -> Result<Option<String>, PublishError> {
        Ok(None)
    }
}

#[async_trait]
impl ObjectStorageStreamingService for RecordingObjectStorage {
    async fn put_streaming_object(
        &self,
        request: StreamingPutObjectRequest,
    ) -> Result<(), PublishError> {
        let key = request.key;
        let content_type = request.content_type;
        let write_mode = request.write_mode;
        let size_bytes = request.size_bytes;
        let body = request
            .body
            .collect()
            .await
            .map_err(|error| {
                PublishError::Infrastructure(format!("streaming test body read failed: {error}"))
            })?
            .into_bytes()
            .to_vec();
        lock(&self.streaming_writes, "streaming_writes")?.push(StreamingWriteRecord {
            key,
            content_type,
            write_mode,
            body,
            size_bytes,
        });
        Ok(())
    }

    async fn read_object_sha256_and_size_by_rehash(
        &self,
        _key: &str,
    ) -> Result<Option<StreamingObjectRehash>, PublishError> {
        Ok(self.held.clone())
    }
}

fn lock<'a, T>(mutex: &'a Mutex<T>, name: &'static str) -> Result<MutexGuard<'a, T>, PublishError> {
    mutex
        .lock()
        .map_err(|_| PublishError::Infrastructure(format!("{name} mutex poisoned")))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut checksum, byte| {
            use std::fmt::Write as _;

            let _ = write!(&mut checksum, "{byte:02x}");
            checksum
        })
}

fn lookup_from<const N: usize>(
    entries: [(&'static str, &'static str); N],
) -> impl Fn(&str) -> anyhow::Result<Option<String>> {
    let values: BTreeMap<&'static str, &'static str> = entries.into_iter().collect();
    move |name| Ok(values.get(name).map(|value| (*value).to_owned()))
}

fn zip_with_entry(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut buffer = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut buffer);
        writer
            .start_file(name, SimpleFileOptions::default())
            .expect("start zip file");
        writer.write_all(bytes).expect("write zip entry");
        writer.finish().expect("finish zip");
    }
    buffer.into_inner()
}

fn sample_bronze_commit_config() -> ProviderAcquisitionBronzeCommitConfig {
    ProviderAcquisitionBronzeCommitConfig {
        source_slug: "vworldkr__parcel".to_owned(),
        source_name: "V-World parcel dataset file".to_owned(),
        provider: "vworld.kr".to_owned(),
        dataset_name: "parcel".to_owned(),
        base_uri: Some("https://www.vworld.kr".to_owned()),
        terms_url: Some("https://www.vworld.kr/dev/v4dv_2ddataguide_s002.do".to_owned()),
        operation: "parcel".to_owned(),
        provider_file_id: "20991231DS99991-9002".to_owned(),
        provider_file_name: "9002.zip".to_owned(),
        provider_file_period: None,
        provider_snapshot_date: None,
        provider_updated_at: None,
        content_addressed: false,
    }
}

/// A provider that answers each connection with the next scripted response and then closes it, so
/// a response can declare more bytes than it sends (the RAON handler on 2026-11-12).
/// Returns its base URL and the request heads it read, in order.
async fn cutting_provider(
    responses: Vec<(String, Vec<u8>)>,
) -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind the test provider");
    let base = format!("http://{}", listener.local_addr().expect("its address"));
    let heads = std::sync::Arc::new(Mutex::new(Vec::new()));
    let recorded = heads.clone();
    tokio::spawn(async move {
        for (head, body) in responses {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut request = Vec::new();
            let mut buffer = [0_u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = socket.read(&mut buffer).await.expect("read the request");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            recorded
                .lock()
                .expect("heads")
                .push(String::from_utf8_lossy(&request).to_ascii_lowercase());
            socket
                .write_all(head.as_bytes())
                .await
                .expect("write the head");
            socket.write_all(&body).await.expect("write the body");
            socket.shutdown().await.ok();
        }
    });
    (base, heads)
}

fn cut_replay_request(base: &str, size: usize) -> ProviderAcquisitionReplayRequest {
    ProviderAcquisitionReplayRequest {
        schema_version: "foundation-platform.provider_acquisition_replay_request.v1".to_owned(),
        landing_object_key:
            "landing/provider=vworldkr/acquisition=raon_kupload_browser/job_id=job-cut/file.zip"
                .to_owned(),
        replay_url: format!("{base}/vwDnMng/raonkupload/handler/raonkhandler.jsp?k00=secret"),
        method: "GET".to_owned(),
        request_content_type: String::new(),
        post_data: String::new(),
        provider_declared_size_bytes: Some(size as u64),
        expected_size_bytes: None,
        cookie_header: None,
        user_agent: None,
        referer_url: None,
    }
}

fn large_zip() -> Vec<u8> {
    let content: Vec<u8> = (0..200_000_u32).flat_map(u32::to_le_bytes).collect();
    zip_with_entry("data.bin", &content)
}

#[tokio::test]
async fn a_body_the_provider_closed_early_resumes_from_where_it_ended() {
    // 2026-11-12: AL_D155_41 (926 MB) ended after six minutes with `end of file before message
    // length reached` and the run failed it from zero. A provider that serves ranges continues.
    let zip_bytes = large_zip();
    let half = zip_bytes.len() / 2;
    let total = zip_bytes.len();
    // The resumed request asks again for the staged tail it checks (RESUME_OVERLAP_BYTES).
    let from = half - 64 * 1024;
    let (base, heads) = cutting_provider(vec![
        (
            format!("HTTP/1.1 200 OK\r\ncontent-type: application/zip\r\naccept-ranges: bytes\r\ncontent-length: {total}\r\nconnection: close\r\n\r\n"),
            zip_bytes[..half].to_vec(),
        ),
        (
            format!("HTTP/1.1 206 Partial Content\r\ncontent-type: application/zip\r\ncontent-range: bytes {from}-{}/{total}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", total - 1, total - from),
            zip_bytes[from..].to_vec(),
        ),
    ])
    .await;
    let storage = RecordingObjectStorage::default();

    let report = stream_replay_request_to_landing(
        &storage,
        &cut_replay_request(&base, total),
        &reqwest::Client::new(),
    )
    .await
    .expect("the replay resumes");

    let writes = storage.streaming_writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].body, zip_bytes);
    assert_eq!(report.checksum_sha256, sha256_hex(&zip_bytes));
    let heads = heads.lock().expect("heads").clone();
    assert_eq!(heads.len(), 2);
    assert!(!heads[0].contains("range:"), "{}", heads[0]);
    assert!(
        heads[1].contains(&format!("range: bytes={from}-")),
        "{}",
        heads[1]
    );
}

#[tokio::test]
async fn a_provider_that_serves_no_ranges_is_asked_again_from_the_first_byte() {
    // 2026-11-12: AL_D155_47 ended two seconds in. Without a range the next answer is the whole
    // body, written over what the first left.
    let zip_bytes = large_zip();
    let total = zip_bytes.len();
    let whole = format!("HTTP/1.1 200 OK\r\ncontent-type: application/zip\r\ncontent-length: {total}\r\nconnection: close\r\n\r\n");
    let (base, heads) = cutting_provider(vec![
        (whole.clone(), zip_bytes[..1000].to_vec()),
        (whole, zip_bytes.clone()),
    ])
    .await;
    let storage = RecordingObjectStorage::default();

    stream_replay_request_to_landing(
        &storage,
        &cut_replay_request(&base, total),
        &reqwest::Client::new(),
    )
    .await
    .expect("the second whole answer lands");

    assert_eq!(storage.streaming_writes()[0].body, zip_bytes);
    let heads = heads.lock().expect("heads").clone();
    assert_eq!(heads.len(), 2);
    assert!(!heads[1].contains("range:"), "{}", heads[1]);
}

#[tokio::test]
async fn a_body_cut_on_every_attempt_fails_and_lands_nothing() {
    let zip_bytes = large_zip();
    let total = zip_bytes.len();
    let cut = (
        format!("HTTP/1.1 200 OK\r\ncontent-type: application/zip\r\ncontent-length: {total}\r\nconnection: close\r\n\r\n"),
        zip_bytes[..1000].to_vec(),
    );
    let (base, heads) = cutting_provider(vec![cut.clone(), cut.clone(), cut.clone(), cut]).await;
    let storage = RecordingObjectStorage::default();

    let error = stream_replay_request_to_landing(
        &storage,
        &cut_replay_request(&base, total),
        &reqwest::Client::new(),
    )
    .await
    .expect_err("four cut answers fail the replay");

    assert!(
        format!("{error:#}").contains("ended early on all 4 attempts (4 requests)"),
        "{error:#}"
    );
    assert!(storage.streaming_writes().is_empty());
    assert_eq!(heads.lock().expect("heads").len(), 4);
}

#[tokio::test]
async fn a_resumed_body_that_grows_on_every_request_is_followed_past_four_requests() {
    // 2026-11-18 05:07..05:24Z: 국토계획/관리지역 ended early on four requests in a row and failed the
    // sweep. A request that resumed and added bytes is progress, not a failed attempt.
    let zip_bytes = large_zip();
    let total = zip_bytes.len();
    let cuts = [
        0,
        total / 6,
        2 * total / 6,
        3 * total / 6,
        4 * total / 6,
        5 * total / 6,
        total,
    ];
    let mut responses = vec![(
        format!("HTTP/1.1 200 OK\r\ncontent-type: application/zip\r\naccept-ranges: bytes\r\ncontent-length: {total}\r\nconnection: close\r\n\r\n"),
        zip_bytes[..cuts[1]].to_vec(),
    )];
    for pair in cuts[1..].windows(2) {
        // Each resumed request starts at the staged tail it checks (RESUME_OVERLAP_BYTES before the end).
        let (from, to) = (pair[0] - 64 * 1024, pair[1]);
        responses.push((
            format!("HTTP/1.1 206 Partial Content\r\ncontent-type: application/zip\r\ncontent-range: bytes {from}-{}/{total}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", total - 1, total - from),
            zip_bytes[from..to].to_vec(),
        ));
    }
    let (base, heads) = cutting_provider(responses).await;
    let storage = RecordingObjectStorage::default();

    stream_replay_request_to_landing(
        &storage,
        &cut_replay_request(&base, total),
        &reqwest::Client::new(),
    )
    .await
    .expect("six resumed requests land the body");

    assert_eq!(storage.streaming_writes()[0].body, zip_bytes);
    assert_eq!(heads.lock().expect("heads").len(), 6);
}

#[tokio::test]
async fn a_range_that_is_not_the_staged_body_starts_the_replay_again_from_the_first_byte() {
    // 2026-11-29 and 12-02 (W123h): two RAON files resumed into ZIPs whose entries did not read. The resumed answer's
    // first bytes are the staged tail asked again; other bytes there mean another body.
    let zip_bytes = large_zip();
    let half = zip_bytes.len() / 2;
    let total = zip_bytes.len();
    let from = half - 64 * 1024;
    let mut other = zip_bytes[from..].to_vec();
    other[0] ^= 0xff;
    let (base, heads) = cutting_provider(vec![
        (
            format!("HTTP/1.1 200 OK\r\ncontent-type: application/zip\r\naccept-ranges: bytes\r\ncontent-length: {total}\r\nconnection: close\r\n\r\n"),
            zip_bytes[..half].to_vec(),
        ),
        (
            format!("HTTP/1.1 206 Partial Content\r\ncontent-type: application/zip\r\ncontent-range: bytes {from}-{}/{total}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", total - 1, total - from),
            other,
        ),
        (
            format!("HTTP/1.1 200 OK\r\ncontent-type: application/zip\r\naccept-ranges: bytes\r\ncontent-length: {total}\r\nconnection: close\r\n\r\n"),
            zip_bytes.clone(),
        ),
    ])
    .await;
    let storage = RecordingObjectStorage::default();

    stream_replay_request_to_landing(
        &storage,
        &cut_replay_request(&base, total),
        &reqwest::Client::new(),
    )
    .await
    .expect("the whole body asked again lands");

    assert_eq!(storage.streaming_writes()[0].body, zip_bytes);
    let heads = heads.lock().expect("heads").clone();
    assert_eq!(heads.len(), 3);
    assert!(!heads[2].contains("range:"), "{}", heads[2]);
}

#[tokio::test]
async fn a_staged_replay_is_recorded_as_the_providers_file() {
    let (temp_dir, staged) = staged_fixture(b"PK\x03\x04provider zip bytes").await;
    let ledger = RecordingLedger::default();
    let at = chrono::DateTime::parse_from_rfc3339("2099-02-01T03:04:05Z")
        .expect("a time")
        .to_utc();
    commit_staged_replay_to_bronze(
        &RecordingObjectStorage::default(),
        &ledger,
        &sample_bronze_commit_config(),
        &staged,
        "application/zip",
        at,
    )
    .await
    .expect("the staged replay lands");
    let sha = "57fcb075be204182c3aa5cde910a6987ae6e58b8c06ee2dbfafec89f15c42139";
    assert_eq!(
        ledger.one_landing().expect("one landing"),
        json!({
            "source": {
                "slug": "vworldkr__parcel",
                "name": "V-World parcel dataset file",
                "provider": "vworld.kr",
                "dataset_name": "parcel",
                "base_url": "https://www.vworld.kr",
                "auth_kind": "Manual",
                "payload_format": "Zip",
                "terms_url": "https://www.vworld.kr/dev/v4dv_2ddataguide_s002.do",
                "is_active": true,
                "created_at": "2099-02-01T03:04:05Z",
                "updated_at": "2099-02-01T03:04:05Z",
                "version": 1,
            },
            "run": {
                "trigger": "Manual",
                "status": "Running",
                "request_params": {
                    "sourceAcquisitionLane": "provider_acquisition_replay",
                    "operation": "parcel",
                    "providerFileId": "20991231DS99991-9002",
                    "providerFileName": "9002.zip",
                    "sourceSlug": "vworldkr__parcel",
                    "objectKey": "bronze/source=vworldkr__parcel/20991231DS99991-9002.zip",
                },
                "started_at": "2099-02-01T03:04:05Z",
                "logical_records_seen": 0,
                "objects_written": 0,
                "created_at": "2099-02-01T03:04:05Z",
                "updated_at": "2099-02-01T03:04:05Z",
                "version": 1,
            },
            "object": {
                "source_partition_key": "operation=parcel/provider_file_id=20991231DS99991-9002",
                "source_identity_key": "provider_file_id=20991231DS99991-9002",
                "dedupe_key": format!(
                    "vworldkr__parcel:provider_file_id=20991231DS99991-9002:sha256={sha}"
                ),
                "request_params": {
                    "operation": "parcel",
                    "provider_file_period": null,
                    "provider_snapshot_date": null,
                    "provider_file_id": "20991231DS99991-9002",
                    "provider_file_name": "9002.zip",
                    "provider_updated_at": null,
                    "raw_preserved": true,
                },
                "object_key": "bronze/source=vworldkr__parcel/20991231DS99991-9002.zip",
                "checksum_sha256": sha,
                "content_type": "application/zip",
                "size_bytes": 22,
                "collected_at": "2099-02-01T03:04:05Z",
                "snapshot_period": "2099-02",
                "snapshot_date": "2099-02-01",
                "snapshot_granularity": "Day",
                "snapshot_basis": "CollectedAtFallback",
                "provider_file_id": "20991231DS99991-9002",
                "provider_file_name": "9002.zip",
                "created_at": "2099-02-01T03:04:05Z",
            },
            "end": {
                "status": "succeeded",
                "logical_records_seen": 0,
                "objects_written": 1,
                "error_message": null,
            },
        })
    );
    tokio::fs::remove_dir_all(temp_dir)
        .await
        .expect("remove temp dir");
}
