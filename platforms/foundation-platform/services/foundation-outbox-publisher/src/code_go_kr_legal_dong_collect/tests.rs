use anyhow::Context;
use foundation_outbox::FileObjectStorage;
use foundation_publisher_collection::recording_ledger::RecordingLedger;
use serde_json::json;
use uuid::Uuid;

use super::{
    persist, plan, request_form, source_contract, CollectConfig, Fetched, DATASET_SLUG, OPERATION,
    PREFIX, PROBE_FILE_ID, TABLE_FILE_ID,
};

fn at() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339("2099-01-02T03:04:05Z")
        .map(|value| value.with_timezone(&chrono::Utc))
        .unwrap_or_default()
}

fn table(bytes: &[u8]) -> Fetched {
    Fetched {
        provider_file_id: TABLE_FILE_ID.to_owned(),
        provider_file_name: format!("{TABLE_FILE_ID}.html"),
        content_type: "text/html;charset=UTF-8".to_owned(),
        bytes: bytes.to_vec(),
    }
}

#[test]
fn the_contract_names_no_spacing() -> anyhow::Result<()> {
    // The site's answers set the pace; the contract states no spacing.
    let raw: serde_json::Value = serde_json::from_str(super::CONTRACT_JSON)?;
    assert!(raw.get("request_spacing_seconds").is_none());
    source_contract()?;
    Ok(())
}

#[test]
fn the_probe_is_the_table_form_narrowed_by_its_change_window() -> anyhow::Result<()> {
    // The probe posts the full table's form plus the 변경기간 fields, with the
    // contract's open end (a blank end returns nothing, measured 2026-10-28).
    let contract = source_contract()?;
    let full = request_form(&contract.full_table, None)?;
    assert!(full
        .iter()
        .all(|(name, _)| name != "stdate" && name != "enddate"));
    let since = chrono::NaiveDate::from_ymd_opt(2099, 1, 2).context("date")?;
    let probe = request_form(&contract.full_table, Some(since))?;
    assert_eq!(probe.len(), full.len() + 2);
    assert!(full.iter().all(|pair| probe.contains(pair)));
    assert!(probe.contains(&("stdate".to_owned(), "2099-01-02".to_owned())));
    assert!(probe.contains(&("enddate".to_owned(), "9999-12-31".to_owned())));
    assert_ne!(PROBE_FILE_ID, TABLE_FILE_ID);
    Ok(())
}

#[test]
fn the_notice_board_is_not_a_source() -> anyhow::Result<()> {
    // Only downloaded data is a source. The contract names the full table and
    // nothing of the 코드변경안내 board, so no code path can be pointed at it again by configuration.
    let contract: serde_json::Value = serde_json::from_str(
        foundation_publisher_silver::code_go_kr_legal_dong_contract::CONTRACT_JSON,
    )?;
    let endpoints = contract
        .as_object()
        .map(|object| object.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    for board in ["notice_list", "notice_detail", "attachment"] {
        assert!(
            !endpoints.iter().any(|key| key == board),
            "{board} is back in the contract"
        );
    }
    assert!(
        !foundation_publisher_silver::code_go_kr_legal_dong_contract::CONTRACT_JSON
            .contains("bbsmng")
    );
    Ok(())
}

#[test]
fn the_object_key_follows_the_bulk_layout_and_names_the_bytes_not_the_run() -> anyhow::Result<()> {
    let run = foundation_shared_kernel::ids::IngestionRunId::new(Uuid::new_v4());
    // The snapshot loader recognises a code.go.kr table by this prefix (CODE_GO_KR_TABLE_PREFIX).
    let planned = plan(&table(b"<table></table>"), run, at())?;
    assert_eq!(
        planned.object_key.as_str(),
        format!(
            "bronze/source=codegokr__legal_dong_code/operation=regCodeL/regcode--sha256-{}.html",
            planned.checksum_sha256
        )
    );
    Ok(())
}

#[test]
fn the_dataset_is_registered_in_the_endpoint_catalog() -> anyhow::Result<()> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/public-source-endpoint-catalog.v1.json");
    let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let endpoints = catalog["endpoints"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let slug = collection_domain::source_slug("code.go.kr", DATASET_SLUG)?;
    let entry = endpoints
        .iter()
        .find(|entry| entry["bronze"]["source_slug"] == slug.as_str());
    assert_eq!(
        entry.map(|entry| entry["operation"].clone()),
        Some(serde_json::Value::from(OPERATION)),
        "{slug}"
    );
    // The catalog lists this one code.go.kr dataset and no other.
    let code_go_kr = endpoints
        .iter()
        .filter(|entry| {
            entry["bronze"]["source_slug"]
                .as_str()
                .is_some_and(|value| value.starts_with("codegokr__"))
        })
        .count();
    assert_eq!(code_go_kr, 1);
    Ok(())
}

#[tokio::test]
async fn a_table_is_committed_once_and_a_local_copy_kept() -> anyhow::Result<()> {
    let root = std::env::temp_dir().join(format!("code-go-kr-{}", Uuid::new_v4()));
    let config = CollectConfig {
        base_uri: "http://127.0.0.1:9".to_owned(),
        rate: outbound_http_infrastructure::ProviderRate::new("code.go.kr"),
        live_write: true,
        output_dir: root.join("out"),
        changed_since: None,
        state_dir: None,
    };
    let fetched = table(b"<table><tr><td>synthetic</td></tr></table>");
    let storage = FileObjectStorage::new(root.join("bronze"))?;
    let uow = RecordingLedger::default();
    let object = persist(&config, &fetched, at(), &uow, &storage).await?;
    assert!(object.written);
    assert_eq!(
        std::fs::read(config.output_dir.join(&object.local_path))?,
        fetched.bytes
    );
    assert!(root.join("bronze").join(&object.object_key).exists());
    let sha = "2e858b05b900ddca9e932ba4a8500debf2215987a81e950d8a42ddd35b2a1155";
    assert_eq!(object.checksum_sha256, sha);
    assert_eq!(
        uow.one_landing()?,
        json!({
            "source": {
                "slug": "codegokr__legal_dong_code",
                "name": "행정표준코드 법정동 전체 표",
                "provider": "code.go.kr",
                "dataset_name": "legal_dong_code",
                "base_url": "https://www.code.go.kr",
                "auth_kind": "NoAuth",
                "payload_format": "Html",
                "collection_frequency": "daily",
                "is_active": true,
                "created_at": "2099-01-02T03:04:05Z",
                "updated_at": "2099-01-02T03:04:05Z",
                "version": 1,
            },
            "run": {
                "trigger": "Scheduled",
                "status": "Running",
                "request_params": {
                    "operation": "regCodeL",
                    "objects": 1,
                    "rate": config.rate.evidence(),
                },
                "started_at": "2099-01-02T03:04:05Z",
                "logical_records_seen": 0,
                "objects_written": 0,
                "created_at": "2099-01-02T03:04:05Z",
                "updated_at": "2099-01-02T03:04:05Z",
                "version": 1,
            },
            "object": {
                "source_partition_key": "operation=regCodeL/provider_file_id=regcode",
                "source_identity_key": "provider_file_id=regcode",
                "dedupe_key": format!(
                    "codegokr__legal_dong_code:provider_file_id=regcode:sha256={sha}"
                ),
                "request_params": {
                    "operation": "regCodeL",
                    "provider_file_period": null,
                    "provider_snapshot_date": "2099-01-02",
                    "provider_file_id": "regcode",
                    "provider_file_name": "regcode.html",
                    "provider_updated_at": null,
                    "raw_preserved": true,
                },
                "object_key": format!(
                    "bronze/source=codegokr__legal_dong_code/operation=regCodeL/regcode--sha256-{sha}.html"
                ),
                "checksum_sha256": sha,
                "content_type": "text/html;charset=UTF-8",
                "size_bytes": 42,
                "collected_at": "2099-01-02T03:04:05Z",
                "snapshot_period": "2099-01",
                "snapshot_date": "2099-01-02",
                "snapshot_granularity": "Day",
                "snapshot_basis": "ProviderSnapshotDate",
                "provider_file_id": "regcode",
                "provider_file_name": "regcode.html",
                "created_at": "2099-01-02T03:04:05Z",
            },
            "end": {
                "status": "succeeded",
                "logical_records_seen": 1,
                "objects_written": 1,
                "error_message": null,
            },
        })
    );
    // A retry of the same bytes is the committer's idempotent success, not a second object.
    persist(&config, &fetched, at(), &uow, &storage).await?;
    assert_eq!(uow.objects()?.len(), 1);
    // A changed table, the same run or the next day, is its own object beside the first: the key
    // names the bytes, never the run.
    let later = at() + chrono::Duration::days(1);
    let next = persist(
        &config,
        &table(b"<table>changed</table>"),
        later,
        &uow,
        &storage,
    )
    .await?;
    assert_ne!(next.object_key, object.object_key);
    assert!(root.join("bronze").join(&object.object_key).exists());
    std::fs::remove_dir_all(&root)?;
    assert!(PREFIX.starts_with("FOUNDATION_PLATFORM_"));
    Ok(())
}

#[tokio::test]
async fn a_key_that_holds_other_bytes_is_refused_and_left_as_it_is() -> anyhow::Result<()> {
    let root = std::env::temp_dir().join(format!("code-go-kr-{}", Uuid::new_v4()));
    let config = CollectConfig {
        base_uri: "http://127.0.0.1:9".to_owned(),
        rate: outbound_http_infrastructure::ProviderRate::new("code.go.kr"),
        live_write: true,
        output_dir: root.join("out"),
        changed_since: None,
        state_dir: None,
    };
    let fetched = table(b"<table>synthetic</table>");
    let run = foundation_shared_kernel::ids::IngestionRunId::new(Uuid::new_v4());
    let held = root
        .join("bronze")
        .join(plan(&fetched, run, at())?.object_key.as_str());
    std::fs::create_dir_all(held.parent().context("the key has a folder")?)?;
    std::fs::write(&held, b"other bytes")?;
    let storage = FileObjectStorage::new(root.join("bronze"))?;
    let uow = RecordingLedger::default();
    let refused = persist(&config, &fetched, at(), &uow, &storage).await;
    let error = refused.err().context("other bytes at the key")?;
    assert!(
        format!("{error:#}").contains("checksum conflict"),
        "{error:#}"
    );
    assert_eq!(std::fs::read(&held)?, b"other bytes");
    assert!(uow.objects()?.is_empty());
    let completions = uow.completions()?;
    assert_eq!(completions.len(), 1);
    assert_eq!(
        completions[0].status,
        collection_domain::IngestionRunStatus::Failed
    );
    std::fs::remove_dir_all(&root)?;
    Ok(())
}
