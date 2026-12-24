//! The old collector and the engine over the same portal: the same Bronze keys, bytes and ledger rows.

use collect::{bronze::Bronze, http::Http, seen::Seen, spec::Mode};
use foundation_outbox::FileObjectStorage;
use serde::Serialize;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

use super::*;

const NOW: &str = "uddi:00000000-0000-4000-8000-00000000000a";
const PAST: [(&str, &str, &str); 3] = [
    (
        "uddi:00000000-0000-4000-8000-00000000000b",
        "2099-03-01",
        "FILE_000000000000001",
    ),
    (
        "uddi:00000000-0000-4000-8000-00000000000c_209901011200",
        "2099-02-01",
        "FILE_000000000000002",
    ),
    (
        "uddi:00000000-0000-4000-8000-00000000000d",
        "2099-01-01",
        "FILE_000000000000003",
    ),
];
const ZIP: &[u8] = b"PK\x03\x04synthetic";

/// What a real portal answers `file`: its page, the edition and its file, or the table and its rows.
async fn portal(contract: &SourceContract, file: &ContractFile) -> MockServer {
    let server = MockServer::start().await;
    if let Some(standard) = &file.standard {
        Mock::given(method("GET"))
            .and(path(&contract.standard_download.columns_path))
            .and(query_param("pk", &standard.public_data_pk))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "totalCount": 2,
                "tableVO": {"svcTableNm": "tn_pubr_synthetic_svc", "colNmList": ["ID", "LNMADR"]}
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(&contract.standard_download.rows_path))
            .and(query_param("publicDataPk", &standard.public_data_pk))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"ID": "S9999000002", "LNMADR": "합성도 합성시 가상동 2"},
                {"ID": "S9999000001", "LNMADR": "합성도 합성시 가상동 1"},
            ])))
            .mount(&server)
            .await;
        return server;
    }
    let pk = &file.metadata_query["publicDataPk"];
    Mock::given(method("GET"))
        .and(path(
            contract.dataset_page.path.replace("{publicDataPk}", pk),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!(
            r#"<html><input type="hidden" id="publicDataDetailPk" value="{NOW}" /></html>"#
        )))
        .mount(&server)
        .await;
    for (key, _, id) in PAST.into_iter().chain([(NOW, "", "FILE_000000000000001")]) {
        Mock::given(method("GET"))
            .and(path(&contract.metadata.path))
            .and(query_param("publicDataPk", pk))
            .and(query_param("publicDataDetailPk", key))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "atchFileId": id, "status": "True",
                "dataSetFileDetailInfo": {"updtDt": "2099-01-01 00:00:00.000", "stdrDe": "01/01/2099"}
            })))
            .mount(&server)
            .await;
    }
    let csv = |text: &str| text.as_bytes().to_vec();
    let now = if file.format == FileFormat::Zip {
        ZIP.to_vec()
    } else {
        csv("이름\n합성\n")
    };
    for (id, bytes) in [
        ("FILE_000000000000001", now),
        ("FILE_000000000000002", csv("이름\n지난 판\n")),
        ("FILE_000000000000003", [ZIP, b"earlier"].concat()),
    ] {
        Mock::given(method("GET"))
            .and(path(&contract.download.path))
            .and(query_param("atchFileId", id))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes))
            .mount(&server)
            .await;
    }
    let rows = PAST
        .map(|(key, day, _)| {
            format!(r##"<tr><td><a href="#layer" class="openFileDetailPopup open-modal" data-public-pk="{key}">합성</a></td><td>{day}</td></tr>"##)
        })
        .concat();
    Mock::given(method("POST"))
        .and(path(&contract.past_editions.path))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!(
            "<table><thead><tr><th>데이터명</th><th>등록일</th></tr></thead><tbody>{rows}</tbody></table>"
        )))
        .mount(&server)
        .await;
    server
}

fn row(row: &impl Serialize, without: &[&str]) -> anyhow::Result<JsonValue> {
    let mut row = serde_json::to_value(row)?;
    row.as_object_mut()
        .context("a row")?
        .retain(|name, _| !without.contains(&name.as_str()));
    Ok(row)
}

/// Every row and object of a run, less the random ids and the wall clock.
fn landed(ledger: &RecordingLedger, root: &Path, pass: bool) -> anyhow::Result<Vec<JsonValue>> {
    let mut all = Vec::new();
    for source in ledger.sources()? {
        all.push(row(&source, &["id"])?);
    }
    for run in ledger.runs()? {
        all.push(row(&run, &["id"])?);
    }
    for end in ledger.completions()? {
        all.push(json!([
            end.status.wire_name(),
            end.logical_records_seen,
            end.objects_written,
            end.error_message
        ]));
    }
    // A pass's lines hold the second each was asked, so its bytes are compared line by line.
    let own: &[&str] = if pass {
        &[
            "id",
            "ingestion_run_id",
            "object_key",
            "checksum_sha256",
            "dedupe_key",
            "size_bytes",
        ]
    } else {
        &["id", "ingestion_run_id"]
    };
    for object in ledger.objects()? {
        all.push(row(&object, own)?);
        let key = object.object_key.as_str();
        let bytes = std::fs::read(root.join(key))?;
        if !pass {
            all.push(json!([key, bytes]));
            continue;
        }
        all.push(json!(key.replace(&object.checksum_sha256, "")));
        all.push(json!(object
            .dedupe_key
            .replace(&object.checksum_sha256, "")));
        let mut text = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&bytes[..]), &mut text)?;
        ensure!(text.ends_with('\n'), "{key} ends without a newline");
        for line in text.lines() {
            let mut line: JsonValue = serde_json::from_str(line)?;
            let asked = line["requested_at_utc"].take();
            DateTime::parse_from_rfc3339(asked.as_str().context("when a line was asked")?)?;
            all.push(line);
        }
    }
    Ok(all)
}

#[tokio::test]
async fn the_engine_lands_what_the_old_collector_landed() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let (spec, make) = collect::sources::named("data-go-kr-file-data")?;
    assert_eq!(
        contract.files.keys().collect::<Vec<_>>(),
        spec.datasets.keys().collect::<Vec<_>>()
    );
    let now = DateTime::parse_from_rfc3339("2099-01-02T03:04:05Z")?.to_utc();
    let mut compared = 0;
    for (slug, file) in &contract.files {
        let server = portal(&contract, file).await;
        let (old_root, new_root, scratch) = (
            tempfile::tempdir()?,
            tempfile::tempdir()?,
            tempfile::tempdir()?,
        );
        let config = Config {
            base_uri: server.uri(),
            openapi_base_uri: server.uri(),
            service_key: None,
            rates: Rates::default(),
            live_write: true,
            output_dir: scratch.path().join("output"),
            state_dir: scratch.path().join("state"),
            datasets: slug.clone(),
        };
        let live = Live {
            uow: RecordingLedger::default(),
            storage: Box::new(FileObjectStorage::new(old_root.path())?),
        };
        let dataset = &spec.datasets[slug];
        let (ledger, storage) = (
            RecordingLedger::default(),
            FileObjectStorage::new(new_root.path())?,
        );
        let http = Http::new(&spec, &server.uri())?;
        let mut seen = Seen::nothing(&spec.bronze_source(dataset)?);
        let pass = file.standard.is_some();
        assert_eq!(pass, matches!(dataset.mode, Mode::Pages(_)), "{slug}");
        // The second run finds nothing new in either.
        for _ in 0..2 {
            let (mut requests, mut manifest) = (0, Vec::new());
            collect_one(&contract, file, &config, Some(&live), &mut requests, now).await?;
            if let Some(past) = &file.past_editions {
                collect_past(
                    &contract,
                    file,
                    past,
                    &config,
                    Some(&live),
                    &mut requests,
                    now,
                    &mut manifest,
                )
                .await?;
            }
            let mut out = Bronze::new(&spec, dataset, seen, &ledger, &storage, now);
            let failed = collect::run::collect(&make(dataset), &http, &mut out).await;
            assert!(failed.is_empty(), "{slug}: {failed:?}");
            seen = out.seen;
            let (old, new) = (
                landed(&live.uow, old_root.path(), pass)?,
                landed(&ledger, new_root.path(), pass)?,
            );
            assert_eq!(old, new, "{slug}");
        }
        let objects = ledger.objects()?.len();
        assert_eq!(
            objects,
            if file.past_editions.is_some() { 3 } else { 1 },
            "{slug}"
        );
        compared += objects;
    }
    assert_eq!((contract.files.len(), compared), (17, 21));
    Ok(())
}
