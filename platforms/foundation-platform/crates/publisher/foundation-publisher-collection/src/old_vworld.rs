//! Temporary: the old V-World ingest's landing beside the engine's.
#![allow(dead_code)]

use std::sync::Arc;

use anyhow::Context;
use chrono::{NaiveDate, Utc};
use collect::{
    bronze::Bronze,
    content_spool::SPOOL_MIN_FREE_BYTES,
    mode::releases::{Body, Spool},
    seen::Seen,
    sources::{self, Make},
};
use collection_application::ports::BronzeIngestUnitOfWork;
use collection_application::{
    plan_public_data_bulk_file_storage_location, public_data_bulk_file_request_params,
    PublicDataBulkFileIdentity, PublicDataBulkFileStorageLocationInput,
    PublicDataBulkFileStorageLocationPlan,
};
use collection_domain::{
    IngestionTrigger, SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat,
};
use collection_infrastructure::{
    VWorldDatasetFileClient, VWorldDatasetFileConfig, VWorldDatasetFileInventoryItem,
    VWorldDatasetFileInventorySelector, VWorldDatasetFileStream,
};
use foundation_outbox::{FileObjectStorage, ObjectStorageStreamingService};
use foundation_shared_kernel::ids::{IngestionRunId, SourceCatalogId};
use futures_util::StreamExt as _;
use serde::Serialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;
use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};

use crate::bronze_file_landing::{
    content_named_payload, land_stream, ProviderFile, StreamLanding, StreamPayload,
};
use crate::bulk_streaming_bronze::BronzeStreamingObjectStorageWriter;
use crate::content_spool::{spool_payload, SpoolDir};
use crate::recording_ledger::RecordingLedger;

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
struct VWorldDatasetFileJob {
    endpoint_slug: String,
    source_slug: String,
    source_name: String,
    dataset_name: String,
    base_uri: String,
    terms_url: Option<String>,
    operation: String,
    provider_module: String,
    svc_cde: String,
    ds_id: String,
    files: Vec<VWorldDatasetFileInventoryItem>,
}

fn plan_streamed_file_location(
    job: &VWorldDatasetFileJob,
    inventory_file: &VWorldDatasetFileInventoryItem,
    run_id: IngestionRunId,
    ingest_date: chrono::NaiveDate,
    provider_file_name: String,
) -> anyhow::Result<PublicDataBulkFileStorageLocationPlan> {
    plan_public_data_bulk_file_storage_location(&PublicDataBulkFileStorageLocationInput {
        source_slug: &job.source_slug,
        ingest_date,
        ingestion_run_id: run_id,
        identity: streamed_file_identity(job, inventory_file, provider_file_name),
    })
    .map_err(anyhow::Error::from)
}

fn streamed_file_identity(
    job: &VWorldDatasetFileJob,
    inventory_file: &VWorldDatasetFileInventoryItem,
    provider_file_name: String,
) -> PublicDataBulkFileIdentity {
    PublicDataBulkFileIdentity {
        operation: job.operation.clone(),
        provider_file_period: provider_file_period(inventory_file),
        provider_snapshot_date: provider_snapshot_date(inventory_file),
        provider_file_id: provider_file_id(inventory_file),
        provider_file_name,
        provider_updated_at: provider_updated_at(inventory_file),
    }
}

fn provider_file_period(file: &VWorldDatasetFileInventoryItem) -> Option<String> {
    let value = file.base_ym.trim();
    if value.is_empty() || value == "-" || parse_provider_date(value).is_some() {
        return None;
    }
    Some(value.to_owned())
}

fn provider_snapshot_date(file: &VWorldDatasetFileInventoryItem) -> Option<NaiveDate> {
    parse_provider_date(file.base_ym.trim())
}

fn provider_updated_at(file: &VWorldDatasetFileInventoryItem) -> Option<NaiveDate> {
    let value = file.updated_at.trim();
    if value.is_empty() || value == "-" {
        return None;
    }
    parse_provider_date(value)
}

fn parse_provider_date(value: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()
}

fn provider_file_id(file: &VWorldDatasetFileInventoryItem) -> String {
    format!("{}-{}", file.download_ds_id, file.file_no)
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct VWorldDatasetFilePersistReport {
    object_key: String,
    size_bytes: u64,
}

/// Chooses the key and the write port for one provider file.
///
/// `ProviderFileId` streams the body to the provider-file key, as before. `ContentAddressed` writes
/// the body to the spool while hashing it (no in-memory size cap), names the key after
/// its SHA-256 ([`content_named_payload`]). The spooled file belongs to the write port's body and is
/// removed when that body is dropped, read or not.
async fn plan_payload<'a, Storage>(
    location: &PublicDataBulkFileStorageLocationPlan,
    provider_file_id: &str,
    file: VWorldDatasetFileStream,
    payload_key: PayloadKey<'_>,
    storage: &'a Storage,
) -> anyhow::Result<StreamPayload<'a, Storage>>
where
    Storage: ObjectStorageStreamingService + ?Sized,
{
    let content_type = file.content_type.clone();
    let expected_size_bytes = file.expected_size_bytes.with_context(|| {
        format!(
            "provider file {provider_file_id} omitted Content-Length; streaming single-pass Bronze upload requires an exact length"
        )
    })?;
    let spool = match payload_key {
        PayloadKey::ProviderFileId => {
            return Ok(StreamPayload {
                object_key: location.object_key.clone(),
                content_type: content_type.clone(),
                size_bytes: expected_size_bytes,
                checksum_sha256: None,
                writer: BronzeStreamingObjectStorageWriter::new(
                    storage,
                    content_type,
                    file.into_body_stream(),
                ),
            });
        }
        PayloadKey::ContentAddressed(spool) => spool,
    };
    let spooled = Arc::new(
        spool_payload(
            spool,
            file.into_body_stream(),
            &content_type,
            expected_size_bytes,
            provider_file_id,
        )
        .await?,
    );
    content_named_payload(storage, location, &content_type, spooled.hashed_file()).await
}

/// How one run keys what it lands: by provider file id, or by content through a spool.
#[derive(Clone, Copy)]
enum PayloadKey<'s> {
    ProviderFileId,
    ContentAddressed(&'s SpoolDir),
}

#[allow(clippy::too_many_arguments)]
async fn persist_file_stream_with_adapters<Uow, Storage>(
    job: &VWorldDatasetFileJob,
    inventory_file: &VWorldDatasetFileInventoryItem,
    run_id: IngestionRunId,
    started_at: chrono::DateTime<Utc>,
    file: VWorldDatasetFileStream,
    payload_key: PayloadKey<'_>,
    uow: &Uow,
    storage: &Storage,
) -> anyhow::Result<VWorldDatasetFilePersistReport>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageStreamingService + ?Sized,
{
    let provider_file_name = file.provider_file_name.clone();
    let location = plan_streamed_file_location(
        job,
        inventory_file,
        run_id,
        started_at.date_naive(),
        provider_file_name.clone(),
    )
    .context("failed to plan VWorld dataset Bronze object location")?;
    let identity = streamed_file_identity(job, inventory_file, provider_file_name);
    let payload = plan_payload(
        &location,
        &identity.provider_file_id,
        file,
        payload_key,
        storage,
    )
    .await?;
    let run_params = initial_batch_request_params(
        job,
        inventory_file,
        &identity.provider_file_name,
        payload.object_key.as_str(),
    );
    let outcome = land_stream(
        uow,
        StreamLanding {
            source: &source_catalog_entry(job, started_at),
            trigger: IngestionTrigger::Manual,
            run_id,
            run_params,
            location,
            payload,
            request_params: public_data_bulk_file_request_params(&identity),
            provider_file: ProviderFile {
                id: identity.provider_file_id,
                name: identity.provider_file_name,
            },
            provider_updated_at: identity.provider_updated_at,
            at: started_at,
        },
    )
    .await?;
    Ok(VWorldDatasetFilePersistReport {
        object_key: outcome.object_key,
        size_bytes: outcome.size_bytes,
    })
}

fn source_catalog_entry(
    job: &VWorldDatasetFileJob,
    now: chrono::DateTime<Utc>,
) -> SourceCatalogEntry {
    SourceCatalogEntry {
        id: SourceCatalogId::new(Uuid::new_v4()),
        slug: job.source_slug.clone(),
        name: job.source_name.clone(),
        provider: "vworld.kr".to_owned(),
        dataset_name: job.dataset_name.clone(),
        base_url: Some(job.base_uri.clone()),
        auth_kind: SourceAuthKind::Manual,
        payload_format: SourcePayloadFormat::Unknown,
        license_name: None,
        license_url: None,
        terms_url: job.terms_url.clone(),
        collection_frequency: None,
        is_active: true,
        created_at: now,
        updated_at: now,
        version: 1,
    }
}

fn initial_batch_request_params(
    job: &VWorldDatasetFileJob,
    inventory_file: &VWorldDatasetFileInventoryItem,
    provider_file_name: &str,
    object_key: &str,
) -> JsonValue {
    json!({
        "sourceAcquisitionLane": "provider_dataset_file",
        "endpointSlug": job.endpoint_slug,
        "operation": job.operation,
        "svcCde": job.svc_cde,
        "dsId": job.ds_id,
        "downloadDsId": inventory_file.download_ds_id,
        "fileNo": inventory_file.file_no,
        "providerFileName": provider_file_name,
        "downloadKind": inventory_file.download_kind,
        "objectKey": object_key
    })
}

const TERMS: &str = "https://www.vworld.kr/dtmk/dtmk_ntads_s001.do";

fn html_row(number: &str, name: &str, edition: &str, day: &str) -> String {
    format!(
        r#"<li><div class="check only"><input type="checkbox" id="chkDs" name="chkDs" value="{number}"></div>
        <div class="item row"><div class="less"><div class="format"><span class="shp">SHP</span></div><div class="tit min">{name}</div></div>
        <div class="txt"><span>size<em>1</em>MB</span><span>kind<em>data</em></span><span>base<em>{edition}</em></span><span>updated<em>{day}</em></span></div></div>
        <div class="btns"><button type="button" onClick="listFnc.download('30001', '{number}', '1' );">download</button></div></li>"#
    )
}

fn row(row: &impl Serialize, without: &[&str]) -> anyhow::Result<JsonValue> {
    let mut row = serde_json::to_value(row)?;
    let fields = row.as_object_mut().context("a row")?;
    fields.retain(|name, _| !without.contains(&name.as_str()));
    Ok(row)
}

/// Every row and object, less the random ids and what a run says of itself.
fn landed(ledger: &RecordingLedger, root: &std::path::Path) -> anyhow::Result<Vec<JsonValue>> {
    let mut all = Vec::new();
    for source in ledger.sources()? {
        all.push(row(&source, &["id"])?);
    }
    for run in ledger.runs()? {
        all.push(row(
            &run,
            &["id", "source_catalog_id", "trigger", "request_params"],
        )?);
    }
    for end in ledger.completions()? {
        all.push(json!([
            end.status.wire_name(),
            end.logical_records_seen,
            end.objects_written,
            end.error_message
        ]));
    }
    for object in ledger.objects()? {
        all.push(row(
            &object,
            &["id", "ingestion_run_id", "source_catalog_id"],
        )?);
        let key = object.object_key.as_str();
        all.push(json!([key, std::fs::read(root.join(key))?]));
    }
    Ok(all)
}

fn room(_: &std::path::Path) -> anyhow::Result<u64> {
    Ok(SPOOL_MIN_FREE_BYTES * 2)
}

#[tokio::test]
async fn the_engine_lands_what_the_old_ingest_landed() -> anyhow::Result<()> {
    let catalog: JsonValue = serde_json::from_str(include_str!("old_vworld/old-catalog.json"))?;
    let (mut spec, make) = sources::named("vworld-dataset")?;
    let site = MockServer::start().await;
    spec.base_url = site.uri();
    let at = chrono::DateTime::parse_from_rfc3339("2099-06-04T03:04:05Z")?.to_utc();
    let mut compared = 0;
    let old_entries = catalog["endpoints"]
        .as_array()
        .context("endpoints")?
        .iter()
        .filter(|entry| entry["provider_dataset_selector"].is_object())
        .count();
    for (slug, dataset) in &spec.datasets {
        let source = spec.bronze_source(dataset)?;
        let entry = catalog["endpoints"]
            .as_array()
            .context("endpoints")?
            .iter()
            .find(|entry| {
                entry["bronze"]["source_slug"] == json!(source)
                    && entry["provider_dataset_selector"].is_object()
            })
            .with_context(|| format!("the old catalog has no {source}"))?;
        let text = |value: &JsonValue| value.as_str().unwrap_or_default().to_owned();
        let selector = &entry["provider_dataset_selector"];
        let job = VWorldDatasetFileJob {
            endpoint_slug: text(&entry["endpoint_slug"]),
            source_slug: source.clone(),
            source_name: text(&entry["display_name_ko"]),
            dataset_name: text(&entry["operation"]),
            base_uri: site.uri(),
            terms_url: Some(TERMS.to_owned()),
            operation: text(&entry["operation"]),
            provider_module: text(&entry["operation"]),
            svc_cde: text(&selector["svc_cde"]),
            ds_id: text(&selector["ds_id"]),
            files: Vec::new(),
        };
        let listed = dataset.releases()?;
        assert_eq!(
            (&listed.service, &listed.pk),
            (&job.svc_cde, &job.ds_id),
            "{slug}"
        );

        site.reset().await;
        let name = |number: u8| {
            if slug == "parcel_number_change_history" {
                format!("ABPD_UNQ_NO_CHG_HIST_{number}.zip")
            } else {
                format!("SYNTHETIC_{number}.zip")
            }
        };
        let rows = [
            html_row("9001", &name(1), "2099-05", "2099-05-13"),
            html_row("9002", &name(2), "2099-05-20", "2099-05-21"),
            html_row("9003", &name(3), "-", "2099-04-10"),
            html_row("9004", &name(4), "2098", "-"),
        ];
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string(format!(
                r#"<html><div class="count"><span>Total <b>{}</b></span> <b>1</b> / 1 page</div><ul>{}</ul></html>"#,
                rows.len(),
                rows.concat()
            )))
            .mount(&site)
            .await;
        let old_list = VWorldDatasetFileClient::new(&VWorldDatasetFileConfig {
            base_uri: site.uri(),
            user_agent: "test".to_owned(),
            page_size: 100,
            cookie_header: None,
        })?
        .fetch_dataset_file_inventory(&VWorldDatasetFileInventorySelector {
            svc_cde: job.svc_cde.clone(),
            ds_id: job.ds_id.clone(),
            listed_from: listed.listed_from.clone(),
        })
        .await?;
        let Make::Catalogue(of) = make else {
            anyhow::bail!("the source lists no releases");
        };
        let new_list = of(&spec, dataset)?.list().await?;
        assert_eq!((old_list.len(), new_list.len()), (4, 4), "{slug}");

        let (old_root, new_root) = (tempfile::tempdir()?, tempfile::tempdir()?);
        let (old_ledger, new_ledger) = (RecordingLedger::default(), RecordingLedger::default());
        let old_store = FileObjectStorage::new(old_root.path().join("store"))?;
        let new_store = FileObjectStorage::new(new_root.path().join("store"))?;
        let old_spool = SpoolDir::with_free_bytes(&old_root.path().join("spool"), room)?;
        let spool = Spool {
            dir: SpoolDir::with_free_bytes(&new_root.path().join("spool"), room)?,
            storage: &new_store,
        };
        let out = Bronze::new(
            &spec,
            dataset,
            Seen::nothing(&source),
            &new_ledger,
            &new_store,
            at,
        );
        for (index, (old, new)) in old_list.iter().zip(&new_list).enumerate() {
            let bytes = format!("PK\u{3}\u{4}{slug} {index}").into_bytes();
            let sent = format!("합성_{index}.zip");
            let stream =
                || futures_util::stream::iter([Ok(bytes::Bytes::from(bytes.clone()))]).boxed();
            let length = u64::try_from(bytes.len())?;
            persist_file_stream_with_adapters(
                &job,
                old,
                IngestionRunId::new(Uuid::new_v4()),
                at,
                VWorldDatasetFileStream::from_body_stream(
                    "application/zip".to_owned(),
                    sent.clone(),
                    Some(length),
                    stream(),
                ),
                PayloadKey::ContentAddressed(&old_spool),
                &old_ledger,
                &old_store,
            )
            .await?;
            let body = Body {
                name: sent,
                content_type: "application/zip".to_owned(),
                bytes: length,
                stream: stream(),
            };
            out.stream(new, body, &spool).await?;
        }
        let (old, new) = (
            landed(&old_ledger, &old_root.path().join("store"))?,
            landed(&new_ledger, &new_root.path().join("store"))?,
        );
        assert_eq!(old.len(), new.len(), "{slug}");
        for (old, new) in old.iter().zip(&new) {
            assert_eq!(old, new, "{slug}");
            compared += 1;
        }
    }
    println!(
        "compared {compared} rows and objects of {} datasets; the old catalog names {old_entries}",
        spec.datasets.len()
    );
    assert_eq!(spec.datasets.len(), old_entries);
    Ok(())
}
