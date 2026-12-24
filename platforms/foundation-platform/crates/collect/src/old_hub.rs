//! Temporary: the old HUB ingest's landing beside the engine's.

use anyhow::Context;
use chrono::Utc;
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
    BuildingHubBulkClient, BuildingHubBulkConfig, BuildingHubBulkDownloadRequest,
    BuildingHubBulkFileStream,
};
use foundation_outbox::{FileObjectStorage, ObjectStorageStreamingService};
use foundation_shared_kernel::ids::{BronzeObjectId, IngestionRunId, SourceCatalogId};
use serde::Serialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;
use wiremock::{
    matchers::{body_string_contains, method},
    Mock, MockServer, ResponseTemplate,
};

use crate::{
    bronze::Bronze,
    bronze_file_landing::{land_stream, ProviderFile, StreamLanding, StreamPayload},
    bulk_streaming_bronze::BronzeStreamingObjectStorageWriter,
    content_spool::SpoolDir,
    mode::releases::{receive, Spool},
    recording_ledger::RecordingLedger,
    seen::Seen,
    sources,
};

/// The old catalog's rows: the Bronze source, its name, its operation and the two codes of its task.
const OLD: &[(&str, &str, &str, &str, &str)] = &[
    (
        "hubgokr__building_energy_monthly_electricity",
        "건물 전기 사용량 파일",
        "building_energy_monthly_electricity",
        "08",
        "0801",
    ),
    (
        "hubgokr__building_energy_monthly_gas",
        "건물 가스 사용량 파일",
        "building_energy_monthly_gas",
        "08",
        "0802",
    ),
    (
        "hubgokr__building_maintenance_inspection_agency",
        "점검기관",
        "building_maintenance_inspection_agency",
        "06",
        "0606",
    ),
    (
        "hubgokr__building_maintenance_regular_inspection_history",
        "정기점검이력",
        "building_maintenance_regular_inspection_history",
        "06",
        "0607",
    ),
    (
        "hubgokr__building_permit_annex_parking",
        "부설주차장",
        "building_permit_annex_parking",
        "01",
        "0111",
    ),
    (
        "hubgokr__building_permit_basis_outline",
        "기본개요",
        "building_permit_basis_outline",
        "01",
        "0101",
    ),
    (
        "hubgokr__building_permit_building_outline",
        "동별개요",
        "building_permit_building_outline",
        "01",
        "0102",
    ),
    (
        "hubgokr__building_permit_demolition_loss",
        "철거멸실관리대장",
        "building_permit_demolition_loss",
        "01",
        "0107",
    ),
    (
        "hubgokr__building_permit_district_zone",
        "지역지구구역",
        "building_permit_district_zone",
        "01",
        "0114",
    ),
    (
        "hubgokr__building_permit_exclusive_common_area",
        "전유공용면적",
        "building_permit_exclusive_common_area",
        "01",
        "0112",
    ),
    (
        "hubgokr__building_permit_floor_overview",
        "층별개요",
        "building_permit_floor_overview",
        "01",
        "0103",
    ),
    (
        "hubgokr__building_permit_housing_type",
        "주택유형",
        "building_permit_housing_type",
        "01",
        "0117",
    ),
    (
        "hubgokr__building_permit_major_repair",
        "대수선",
        "building_permit_major_repair",
        "01",
        "0105",
    ),
    (
        "hubgokr__building_permit_parking",
        "주차장",
        "building_permit_parking",
        "01",
        "0110",
    ),
    (
        "hubgokr__building_permit_road_ledger",
        "도로대장",
        "building_permit_road_ledger",
        "01",
        "0115",
    ),
    (
        "hubgokr__building_permit_sewage_facility",
        "오수정화시설",
        "building_permit_sewage_facility",
        "01",
        "0109",
    ),
    (
        "hubgokr__building_permit_site_location",
        "대지위치",
        "building_permit_site_location",
        "01",
        "0116",
    ),
    (
        "hubgokr__building_permit_structure_ledger",
        "공작물관리대장",
        "building_permit_structure_ledger",
        "01",
        "0106",
    ),
    (
        "hubgokr__building_permit_temporary_building",
        "가설건축물",
        "building_permit_temporary_building",
        "01",
        "0108",
    ),
    (
        "hubgokr__building_permit_unit_exclusive_common_area",
        "호별전유공용면적",
        "building_permit_unit_exclusive_common_area",
        "01",
        "0113",
    ),
    (
        "hubgokr__building_permit_unit_outline",
        "호별개요",
        "building_permit_unit_outline",
        "01",
        "0104",
    ),
    (
        "hubgokr__building_register_apartment_price",
        "건축물대장 공동주택 가격 파일",
        "building_register_apartment_price",
        "03",
        "0308",
    ),
    (
        "hubgokr__building_register_basis_outline",
        "건축물대장 기본 정보 파일",
        "building_register_basis_outline",
        "03",
        "0301",
    ),
    (
        "hubgokr__building_register_closed_apartment_price",
        "공동주택가격",
        "building_register_closed_apartment_price",
        "04",
        "0409",
    ),
    (
        "hubgokr__building_register_closed_basis_outline",
        "기본개요",
        "building_register_closed_basis_outline",
        "04",
        "0401",
    ),
    (
        "hubgokr__building_register_closed_district_zone",
        "지역지구구역",
        "building_register_closed_district_zone",
        "04",
        "0410",
    ),
    (
        "hubgokr__building_register_closed_exclusive_common_area",
        "전유공용면적",
        "building_register_closed_exclusive_common_area",
        "04",
        "0406",
    ),
    (
        "hubgokr__building_register_closed_exclusive_unit",
        "전유부",
        "building_register_closed_exclusive_unit",
        "04",
        "0408",
    ),
    (
        "hubgokr__building_register_closed_floor_overview",
        "층별개요",
        "building_register_closed_floor_overview",
        "04",
        "0404",
    ),
    (
        "hubgokr__building_register_closed_main",
        "표제부",
        "building_register_closed_main",
        "04",
        "0403",
    ),
    (
        "hubgokr__building_register_closed_master",
        "총괄표제부",
        "building_register_closed_master",
        "04",
        "0402",
    ),
    (
        "hubgokr__building_register_closed_sewage_facility",
        "오수정화시설",
        "building_register_closed_sewage_facility",
        "04",
        "0407",
    ),
    (
        "hubgokr__building_register_closed_sub_parcel",
        "부속지번",
        "building_register_closed_sub_parcel",
        "04",
        "0405",
    ),
    (
        "hubgokr__building_register_district_zone",
        "건축물대장 지역지구구역 파일",
        "building_register_district_zone",
        "03",
        "0310",
    ),
    (
        "hubgokr__building_register_exclusive_common_area",
        "건축물대장 전유공용면적 파일",
        "building_register_exclusive_common_area",
        "03",
        "0306",
    ),
    (
        "hubgokr__building_register_exclusive_unit",
        "건축물대장 전유부 파일",
        "building_register_exclusive_unit",
        "03",
        "0309",
    ),
    (
        "hubgokr__building_register_floor_overview",
        "건축물대장 층별개요 파일",
        "building_register_floor_overview",
        "03",
        "0304",
    ),
    (
        "hubgokr__building_register_main",
        "건축물대장 표제부 파일",
        "building_register_main",
        "03",
        "0303",
    ),
    (
        "hubgokr__building_register_master",
        "건축물대장 총괄표제부 파일",
        "building_register_master",
        "03",
        "0302",
    ),
    (
        "hubgokr__building_register_sewage_facility",
        "건축물대장 오수정화시설 파일",
        "building_register_sewage_facility",
        "03",
        "0307",
    ),
    (
        "hubgokr__building_register_sub_parcel",
        "건축물대장 부속지번 파일",
        "building_register_sub_parcel",
        "03",
        "0305",
    ),
    (
        "hubgokr__housing_permit_act_outline",
        "행위개요",
        "housing_permit_act_outline",
        "02",
        "0211",
    ),
    (
        "hubgokr__housing_permit_act_unit_exclusive_common_area",
        "행위호전유공용면적",
        "housing_permit_act_unit_exclusive_common_area",
        "02",
        "0210",
    ),
    (
        "hubgokr__housing_permit_ancillary_facility",
        "부대시설",
        "housing_permit_ancillary_facility",
        "02",
        "0205",
    ),
    (
        "hubgokr__housing_permit_annex_parking",
        "부설주차장",
        "housing_permit_annex_parking",
        "02",
        "0208",
    ),
    (
        "hubgokr__housing_permit_basis_outline",
        "기본개요",
        "housing_permit_basis_outline",
        "02",
        "0201",
    ),
    (
        "hubgokr__housing_permit_building_outline",
        "동별개요",
        "housing_permit_building_outline",
        "02",
        "0202",
    ),
    (
        "hubgokr__housing_permit_district_zone",
        "지역지구구역",
        "housing_permit_district_zone",
        "02",
        "0214",
    ),
    (
        "hubgokr__housing_permit_exclusive_common_area",
        "전유공용면적",
        "housing_permit_exclusive_common_area",
        "02",
        "0209",
    ),
    (
        "hubgokr__housing_permit_floor_overview",
        "층별개요",
        "housing_permit_floor_overview",
        "02",
        "0203",
    ),
    (
        "hubgokr__housing_permit_managed_communal_ancillary_welfare_facility",
        "관리공동부대복리시설",
        "housing_permit_managed_communal_ancillary_welfare_facility",
        "02",
        "0213",
    ),
    (
        "hubgokr__housing_permit_managed_communal_type_outline",
        "관리공동형별개요",
        "housing_permit_managed_communal_type_outline",
        "02",
        "0212",
    ),
    (
        "hubgokr__housing_permit_parking",
        "주차장",
        "housing_permit_parking",
        "02",
        "0207",
    ),
    (
        "hubgokr__housing_permit_sewage_facility",
        "오수정화시설",
        "housing_permit_sewage_facility",
        "02",
        "0206",
    ),
    (
        "hubgokr__housing_permit_site_location",
        "대지위치",
        "housing_permit_site_location",
        "02",
        "0215",
    ),
    (
        "hubgokr__housing_permit_unit_outline",
        "호별개요",
        "housing_permit_unit_outline",
        "02",
        "0204",
    ),
    (
        "hubgokr__housing_permit_welfare_sale_facility",
        "복리분양시설",
        "housing_permit_welfare_sale_facility",
        "02",
        "0216",
    ),
];

#[derive(Clone, Debug)]
struct BuildingHubBulkIngestConfig {
    source_slug: String,
    source_name: String,
    provider: String,
    dataset_name: String,
    base_uri: String,
    terms_url: Option<String>,
    operation: String,
    provider_file_period: String,
    provider_file_id: String,
}

fn plan_streamed_file_location(
    config: &BuildingHubBulkIngestConfig,
    run_id: IngestionRunId,
    ingest_date: chrono::NaiveDate,
    provider_file_name: String,
) -> anyhow::Result<PublicDataBulkFileStorageLocationPlan> {
    plan_public_data_bulk_file_storage_location(&PublicDataBulkFileStorageLocationInput {
        source_slug: &config.source_slug,
        ingest_date,
        ingestion_run_id: run_id,
        identity: streamed_file_identity(config, provider_file_name),
    })
    .map_err(anyhow::Error::from)
}

fn streamed_file_identity(
    config: &BuildingHubBulkIngestConfig,
    provider_file_name: String,
) -> PublicDataBulkFileIdentity {
    PublicDataBulkFileIdentity {
        operation: config.operation.clone(),
        provider_file_period: Some(config.provider_file_period.clone()),
        provider_snapshot_date: None,
        provider_file_id: config.provider_file_id.clone(),
        provider_file_name,
        provider_updated_at: None,
    }
}

#[allow(dead_code)]
struct BuildingHubBulkPersistReport {
    run_id: IngestionRunId,
    last_object_key: Option<String>,
    last_bronze_object_id: Option<BronzeObjectId>,
    checksum_sha256: String,
    size_bytes: u64,
    logical_records_seen: u64,
    objects_written: u64,
}

async fn persist_bulk_file_stream_with_adapters<Uow, Storage>(
    config: &BuildingHubBulkIngestConfig,
    run_id: IngestionRunId,
    started_at: chrono::DateTime<Utc>,
    file: BuildingHubBulkFileStream,
    uow: &Uow,
    storage: &Storage,
) -> anyhow::Result<BuildingHubBulkPersistReport>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageStreamingService + ?Sized,
{
    let provider_file_name = file.provider_file_name.clone();
    let location = plan_streamed_file_location(
        config,
        run_id,
        started_at.date_naive(),
        provider_file_name.clone(),
    )
    .context("failed to plan hub.go.kr bulk Bronze object location")?;
    let run_params =
        initial_batch_request_params(config, &provider_file_name, location.object_key.as_str());
    let identity = streamed_file_identity(config, provider_file_name);
    let content_type = file.content_type.clone();
    let size_bytes = file.expected_size_bytes.with_context(|| {
        format!(
            "provider file {} omitted Content-Length; streaming single-pass Bronze upload requires an exact length",
            identity.provider_file_id
        )
    })?;
    let payload = StreamPayload {
        object_key: location.object_key.clone(),
        content_type: content_type.clone(),
        size_bytes,
        checksum_sha256: None,
        writer: BronzeStreamingObjectStorageWriter::new(
            storage,
            content_type,
            file.into_body_stream(),
        ),
    };
    let outcome = land_stream(
        uow,
        StreamLanding {
            source: &source_catalog_entry(config, started_at),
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

    Ok(BuildingHubBulkPersistReport {
        run_id,
        last_object_key: Some(outcome.object_key),
        last_bronze_object_id: Some(outcome.bronze_object_id),
        checksum_sha256: outcome.checksum_sha256,
        size_bytes: outcome.size_bytes,
        logical_records_seen: 0,
        objects_written: 1,
    })
}

fn source_catalog_entry(
    config: &BuildingHubBulkIngestConfig,
    now: chrono::DateTime<Utc>,
) -> SourceCatalogEntry {
    SourceCatalogEntry {
        id: SourceCatalogId::new(Uuid::new_v4()),
        slug: config.source_slug.clone(),
        name: config.source_name.clone(),
        provider: config.provider.clone(),
        dataset_name: config.dataset_name.clone(),
        base_url: Some(config.base_uri.clone()),
        auth_kind: SourceAuthKind::Manual,
        payload_format: SourcePayloadFormat::Zip,
        license_name: None,
        license_url: None,
        terms_url: config.terms_url.clone(),
        collection_frequency: None,
        is_active: true,
        created_at: now,
        updated_at: now,
        version: 1,
    }
}

fn initial_batch_request_params(
    config: &BuildingHubBulkIngestConfig,
    provider_file_name: &str,
    object_key: &str,
) -> JsonValue {
    json!({
        "sourceAcquisitionLane": "bulk_file",
        "operation": config.operation,
        "providerFilePeriod": config.provider_file_period,
        "providerFileId": config.provider_file_id,
        "providerFileName": provider_file_name,
        "objectKey": object_key
    })
}

fn row(row: &impl Serialize, without: &[&str]) -> anyhow::Result<JsonValue> {
    let mut row = serde_json::to_value(row)?;
    let fields = row.as_object_mut().context("a row")?;
    fields.retain(|name, _| !without.contains(&name.as_str()));
    Ok(row)
}

/// Every row and object, less the random ids and what a run says of itself.
pub fn landed(ledger: &RecordingLedger, root: &std::path::Path) -> anyhow::Result<Vec<String>> {
    let mut all = Vec::new();
    for source in ledger.sources()? {
        all.push(row(&source, &["id"])?.to_string());
    }
    for run in ledger.runs()? {
        let run = row(
            &run,
            &["id", "source_catalog_id", "trigger", "request_params"],
        )?;
        all.push(run.to_string());
    }
    for end in ledger.completions()? {
        let counts = (end.logical_records_seen, end.objects_written);
        all.push(format!(
            "{} {counts:?} {:?}",
            end.status.wire_name(),
            end.error_message
        ));
    }
    for object in ledger.objects()? {
        let without = ["id", "ingestion_run_id", "source_catalog_id"];
        all.push(row(&object, &without)?.to_string());
        let key = object.object_key.as_str();
        all.push(format!("{key} {:?}", std::fs::read(root.join(key))?));
    }
    // Files land a few at a time, in no order.
    all.sort();
    Ok(all)
}

#[tokio::test]
async fn the_engine_lands_what_the_old_hub_ingest_landed() -> anyhow::Result<()> {
    let (mut spec, make) = sources::named("building-hub")?;
    let site = MockServer::start().await;
    spec.base_url = site.uri();
    let at = chrono::DateTime::parse_from_rfc3339("2099-06-04T03:04:05Z")?.to_utc();
    let files = |index: usize| {
        [
            (format!("OPN99{index:03}1"), "2099-04"),
            (format!("OPN99{index:03}2"), "2099-05"),
        ]
    };
    let mut list = String::new();
    for (index, (.., group, task)) in OLD.iter().enumerate() {
        for (number, month) in files(index) {
            list.push_str(&format!(
                r#"<li><p class="tagset danger">synthetic</p><p class="tit">synthetic ({month})</p>
                <span class="detail">{month}</span>
                <button onclick="fnDownloadPop('{group}','{task}','{number}')">download</button></li>"#
            ));
            Mock::given(method("POST"))
                .and(body_string_contains(&number))
                .respond_with(
                    ResponseTemplate::new(200)
                        .insert_header(
                            "content-disposition",
                            format!("attachment; filename*=UTF-8''%ED%95%A9%EC%84%B1_{number}.zip"),
                        )
                        .set_body_raw(format!("PK\u{3}\u{4}{number}"), "application/zip"),
                )
                .mount(&site)
                .await;
        }
    }
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(list))
        .expect(1)
        .mount(&site)
        .await;
    let client = BuildingHubBulkClient::new(&BuildingHubBulkConfig {
        base_uri: site.uri(),
        user_agent: "test".to_owned(),
    })?;
    let from = make.catalogue(&spec)?;
    assert_eq!(spec.datasets.len(), OLD.len());
    let mut compared = 0;
    for (index, (source, name, operation, ..)) in OLD.iter().enumerate() {
        let dataset = spec.datasets.get(*operation).context(*operation)?;
        assert_eq!(spec.bronze_source(dataset)?, *source);
        let (old_root, new_root) = (tempfile::tempdir()?, tempfile::tempdir()?);
        let (old_ledger, new_ledger) = (RecordingLedger::default(), RecordingLedger::default());
        let old_store = FileObjectStorage::new(old_root.path().join("store"))?;
        let new_store = FileObjectStorage::new(new_root.path().join("store"))?;
        for (number, month) in files(index) {
            let config = BuildingHubBulkIngestConfig {
                source_slug: (*source).to_owned(),
                source_name: (*name).to_owned(),
                provider: "hub.go.kr".to_owned(),
                dataset_name: (*operation).to_owned(),
                base_uri: site.uri(),
                terms_url: Some(
                    "https://www.hub.go.kr/portal/opn/lps/idx-lgcpt-pvsn-srvc-list.do".to_owned(),
                ),
                operation: (*operation).to_owned(),
                provider_file_period: month.to_owned(),
                provider_file_id: number.clone(),
            };
            let file = client
                .open_file_stream(&BuildingHubBulkDownloadRequest { file_id: number })
                .await?;
            let run = IngestionRunId::new(Uuid::new_v4());
            persist_bulk_file_stream_with_adapters(&config, run, at, file, &old_ledger, &old_store)
                .await?;
        }
        let spool = Spool {
            dir: SpoolDir::with_free_bytes(&new_root.path().join("spool"), |_| Ok(0))?,
            storage: &new_store,
        };
        let mut out = Bronze::new(
            &spec,
            dataset,
            Seen::nothing(source),
            &new_ledger,
            &new_store,
            at,
        );
        let listed = from.list(dataset).await?;
        assert!(receive(&listed, from.as_ref(), &spool, &mut out)
            .await?
            .is_empty());
        let old = landed(&old_ledger, &old_root.path().join("store"))?;
        assert_eq!(
            old,
            landed(&new_ledger, &new_root.path().join("store"))?,
            "{source}"
        );
        compared += old.len();
    }
    println!(
        "compared {compared} rows and objects of {} datasets",
        OLD.len()
    );
    Ok(())
}
