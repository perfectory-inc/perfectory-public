use std::{io::Read as _, path::Path};

use foundation_outbox::FileObjectStorage;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::{
    bronze::Bronze, mode::pages::pass_id, recording_ledger::RecordingLedger, run::collect,
    seen::Seen, sources, spec::Spec,
};

// Synthetic only: made-up file ids and payloads with no real rows (public repository).
const FILE_ID: &str = "FILE_000000000000001";
const OTHER_ID: &str = "FILE_000000000000002";
const NOW: &str = "uddi:00000000-0000-4000-8000-00000000000a";
const PAST_A: &str = "uddi:00000000-0000-4000-8000-00000000000b";
const PAST_B: &str = "uddi:00000000-0000-4000-8000-00000000000c_209901011200";

/// The portal, one dataset's Bronze and what the dataset gave before.
struct Bench {
    spec: Spec,
    portal: MockServer,
    ledger: RecordingLedger,
    storage: FileObjectStorage,
    root: tempfile::TempDir,
}

impl Bench {
    async fn new() -> anyhow::Result<Self> {
        let root = tempfile::tempdir()?;
        Ok(Self {
            spec: sources::named("data-go-kr-file-data")?.0,
            portal: MockServer::start().await,
            ledger: RecordingLedger::default(),
            storage: FileObjectStorage::new(root.path())?,
            root,
        })
    }

    /// Runs the sources of `slug` over `seen`; returns what is seen now, how many objects are new and what failed.
    async fn run(&self, slug: &str, seen: Seen) -> anyhow::Result<(Seen, usize, Vec<String>)> {
        let dataset = &self.spec.datasets[slug];
        let http = Http::new(&self.spec, &self.portal.uri())?;
        let at = chrono::DateTime::parse_from_rfc3339("2099-01-02T03:04:05Z")?.to_utc();
        let mut out = Bronze::new(&self.spec, dataset, seen, &self.ledger, &self.storage, at);
        let failed = collect(&of_dataset(dataset)?, &http, &mut out)
            .await
            .into_iter()
            .map(|(what, error)| format!("{what}: {error:#}"))
            .collect();
        let landed = out.landed();
        Ok((out.seen, landed, failed))
    }

    fn keys(&self) -> anyhow::Result<Vec<String>> {
        Ok(self
            .ledger
            .objects()?
            .iter()
            .map(|object| object.object_key.as_str().to_owned())
            .collect())
    }

    async fn asked(&self, at: &str) -> usize {
        self.portal
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|request| request.url.path() == at)
            .count()
    }

    /// The page of dataset `pk`, showing `edition` in the hidden input and again in a link.
    async fn page(&self, pk: &str, edition: &str) {
        Mock::given(method("GET"))
            .and(path(format!("/data/{pk}/fileData.do")))
            .respond_with(ResponseTemplate::new(200).set_body_string(format!(
                r#"<html><head><meta property="og:title" content="합성 파일_20990101"></head><body><input type="hidden" id="publicDataDetailPk" value="{edition}" /><button onclick="down('{edition}')">내려받기</button></body></html>"#
            )))
            .mount(&self.portal)
            .await;
    }

    async fn edition(&self, key: &str, file: &str, day: &str) {
        Mock::given(method("GET"))
            .and(path(METADATA))
            .and(query_param("publicDataDetailPk", key))
            .and(query_param("recommendDataYn", "Y"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "atchFileId": file, "status": "True", "dataSetFileDetailInfo": {"stdrDe": day}
            })))
            .mount(&self.portal)
            .await;
    }

    async fn file(&self, file: &str, answer: ResponseTemplate) {
        Mock::given(method("GET"))
            .and(path(DOWNLOAD))
            .and(query_param("atchFileId", file))
            .and(query_param("insertDataPrcus", "N"))
            .respond_with(answer)
            .mount(&self.portal)
            .await;
    }

    /// The list of earlier editions, newest first as the portal gives it, behind a header row.
    async fn list(&self, rows: &[(&str, &str)]) {
        Mock::given(method("POST"))
            .and(path(EARLIER))
            .respond_with(ResponseTemplate::new(200).set_body_string(earlier_list(rows)))
            .mount(&self.portal)
            .await;
    }

    /// The keyless download of `pk`: a column list that announces `total` rows, and `pages`.
    async fn table(&self, pk: &str, total: u64, pages: &[Vec<JsonValue>]) {
        Mock::given(method("GET"))
            .and(path(COLUMNS))
            .and(query_param("pk", pk))
            .and(query_param("ext", "CSV"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "totalCount": total,
                "tableVO": {"svcTableNm": "tn_pubr_synthetic_svc", "colNmList": ["SCHOOL_ID", "LNMADR"]}
            })))
            .mount(&self.portal)
            .await;
        for (index, rows) in pages.iter().enumerate() {
            Mock::given(method("GET"))
                .and(path(ROWS))
                .and(query_param("publicDataPk", pk))
                .and(query_param("svcTableNm", "tn_pubr_synthetic_svc"))
                .and(query_param("colNmList", "LNMADR"))
                .and(query_param("perPage", "10000"))
                .and(query_param("page", (index + 1).to_string()))
                .respond_with(ResponseTemplate::new(200).set_body_json(rows))
                .mount(&self.portal)
                .await;
        }
    }
}

fn earlier_list(rows: &[(&str, &str)]) -> String {
    let rows = rows
        .iter()
        .map(|(key, day)| {
            format!(
                r##"<tr><td><a href="#layer" class="openFileDetailPopup open-modal" data-public-pk="{key}">합성 파일_20990101</a></td><td>{day}</td></tr>"##
            )
        })
        .collect::<String>();
    format!("<table><thead><tr><th>데이터명</th><th>등록일</th></tr></thead><tbody>{rows}</tbody></table>")
}

fn nothing(slug: &str) -> Seen {
    Seen::nothing(&format!("datagokr__{slug}"))
}

fn body(bytes: &[u8]) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_bytes(bytes)
}

const ZIP: &[u8] = b"PK\x03\x04synthetic";
const CSV: &[u8] = "사업장명\n".as_bytes();

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

fn unzipped(root: &Path, key: &str) -> anyhow::Result<String> {
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::read(root.join(key))?.as_slice())
        .read_to_string(&mut text)?;
    Ok(text)
}

#[test]
fn every_dataset_is_a_bronze_source_of_its_own() -> anyhow::Result<()> {
    let (spec, _) = sources::named("data-go-kr-file-data")?;
    assert_eq!(spec.datasets.len(), 17);
    for (slug, dataset) in &spec.datasets {
        assert_eq!(spec.bronze_source(dataset)?, format!("datagokr__{slug}"));
        let earlier = matches!(&dataset.mode, Mode::Files(files) if files.past_per_run.is_some());
        assert_eq!(
            of_dataset(dataset)?.len(),
            if earlier { 2 } else { 1 },
            "{slug}"
        );
    }
    let picked = spec.selected("airport, port")?;
    assert_eq!(
        picked.iter().map(|d| d.slug.as_str()).collect::<Vec<_>>(),
        ["airport", "port"]
    );
    for refused in ["airport,airport", "no_such_file", " , "] {
        assert!(spec.selected(refused).is_err(), "{refused}");
    }
    assert!(sources::named("no-such-source").is_err());
    Ok(())
}

#[tokio::test]
async fn a_new_file_lands_once_and_is_not_fetched_again() -> anyhow::Result<()> {
    let bench = Bench::new().await?;
    bench.page("15105482", NOW).await;
    bench.edition(NOW, FILE_ID, "01/01/2099").await;
    bench.file(FILE_ID, body(ZIP)).await;
    let slug = "registered_factory";
    let (seen, landed, failed) = bench.run(slug, nothing(slug)).await?;
    assert_eq!((landed, failed), (1, Vec::new()));
    assert_eq!(
        bench.keys()?,
        [format!(
            "bronze/source=datagokr__registered_factory/registered-factory--sha256-{}.zip",
            sha256(ZIP)
        )]
    );
    assert_eq!(
        seen.last_landed(),
        Some("registered-factory-file-000000000000001")
    );
    let (seen, landed, failed) = bench.run(slug, seen).await?;
    assert_eq!((landed, failed), (0, Vec::new()));
    assert_eq!(bench.asked(DOWNLOAD).await, 1);

    // The same bytes under a new id are the same object: noted, and not new.
    let again = Bench {
        portal: MockServer::start().await,
        ..bench
    };
    again.page("15105482", NOW).await;
    again.edition(NOW, OTHER_ID, "01/01/2099").await;
    again.file(OTHER_ID, body(ZIP)).await;
    let (seen, landed, failed) = again.run(slug, seen).await?;
    assert_eq!((landed, failed), (0, Vec::new()));
    assert_eq!(again.keys()?.len(), 1);
    assert_eq!(
        seen.get("registered-factory-file-000000000000002"),
        Some(sha256(ZIP).as_str())
    );
    assert_eq!(
        seen.last_landed(),
        Some("registered-factory-file-000000000000001")
    );
    Ok(())
}

/// Until 2026-12-22 the contract kept each file's edition key, and four files answered "unchanged" for weeks after the
/// portal showed a newer edition under a key of its own.
#[tokio::test]
async fn an_older_edition_or_a_page_without_one_fails() -> anyhow::Result<()> {
    let bench = Bench::new().await?;
    bench.page("15088273", NOW).await;
    bench.edition(NOW, OTHER_ID, "11/30/2098").await;
    bench.file(OTHER_ID, body(CSV)).await;
    let mut seen = nothing("port");
    seen.note("base-day", "2098-12-31", Utc::now()).await?;
    let (_, landed, failed) = bench.run("port", seen).await?;
    assert_eq!(landed, 0);
    assert!(failed[0].contains("before the landed one's"), "{failed:?}");
    assert_eq!(bench.asked(DOWNLOAD).await, 0);

    let mut seen = nothing("port");
    seen.note("base-day", "2098-10-31", Utc::now()).await?;
    let (seen, landed, failed) = bench.run("port", seen).await?;
    assert_eq!((landed, failed), (1, Vec::new()));
    assert_eq!(seen.get("base-day"), Some("2098-11-30"));

    let closed = Bench::new().await?;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>점검 중</html>"))
        .mount(&closed.portal)
        .await;
    let (_, landed, failed) = closed.run("port", nothing("port")).await?;
    assert_eq!(landed, 0);
    assert!(failed[0].contains("names no current edition"), "{failed:?}");
    Ok(())
}

#[tokio::test]
async fn a_download_that_is_not_the_file_is_refused() -> anyhow::Result<()> {
    let answers: [(&str, &str, &[u8]); 4] = [
        ("registered_factory", "15105482", b"<html>login</html>"),
        (
            "airport",
            "15002851",
            b"  <!DOCTYPE html><html>notice</html>",
        ),
        ("airport", "15002851", b""),
        ("airport", "15002851", ZIP),
    ];
    for (slug, pk, answer) in answers {
        let bench = Bench::new().await?;
        bench.page(pk, NOW).await;
        bench.edition(NOW, FILE_ID, "").await;
        bench.file(FILE_ID, body(answer)).await;
        let (seen, landed, failed) = bench.run(slug, nothing(slug)).await?;
        assert_eq!((landed, failed.len()), (0, 1), "{slug}");
        assert!(bench.keys()?.is_empty() && seen.last_landed().is_none());
    }
    Ok(())
}

/// An earlier edition is asked by its own key and lands as what arrived; one whose file is held is not fetched; one that
/// fails stops nothing and is asked again. The portal's 5xx is asked again in the run, its 4xx is not.
#[tokio::test]
async fn the_earlier_editions_are_walked_oldest_first() -> anyhow::Result<()> {
    let bench = Bench::new().await?;
    let slug = "employment_insurance_workplace";
    bench.page("15002150", NOW).await;
    bench.edition(NOW, FILE_ID, "12/31/2098").await;
    bench.file(FILE_ID, body(ZIP)).await;
    // The current file comes back in the list under a key of its own.
    let same = "uddi:00000000-0000-4000-8000-00000000000d";
    bench
        .list(&[
            (same, "2099-04-01"),
            (PAST_B, "2099-02-01"),
            (PAST_A, "2099-01-01"),
        ])
        .await;
    bench.edition(same, FILE_ID, "12/31/2098").await;
    bench.edition(PAST_A, "FILE_000000000000003", "").await;
    // An old edition writes its day another way; nothing asks it.
    bench.edition(PAST_B, OTHER_ID, "20990101").await;
    bench
        .file("FILE_000000000000003", ResponseTemplate::new(404))
        .await;
    Mock::given(path(DOWNLOAD))
        .and(query_param("atchFileId", OTHER_ID))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .mount(&bench.portal)
        .await;
    bench.file(OTHER_ID, body(CSV)).await;
    let (seen, landed, failed) = bench.run(slug, nothing(slug)).await?;
    assert_eq!(landed, 2);
    assert_eq!(failed.len(), 1);
    assert!(
        failed[0].contains(PAST_A) && failed[0].contains("404"),
        "{failed:?}"
    );
    // Its zip, and an earlier edition that arrived as one CSV.
    let leaf =
        "bronze/source=datagokr__employment_insurance_workplace/employment-insurance-workplace";
    assert_eq!(
        bench.keys()?,
        [
            format!("{leaf}--sha256-{}.zip", sha256(ZIP)),
            format!("{leaf}--sha256-{}.csv", sha256(CSV))
        ]
    );
    let marked: Vec<_> = bench
        .ledger
        .objects()?
        .iter()
        .map(|object| object.request_params["earlier_edition"].clone())
        .collect();
    assert_eq!(marked, [JsonValue::Null, json!(true)]);
    assert_eq!(
        (seen.get(PAST_A), seen.get(PAST_B), seen.get(same)),
        (None, Some(OTHER_ID), Some(FILE_ID))
    );
    // The current file, a 404 asked once, and a 503 asked twice; the list's copy of the current file never.
    assert_eq!(bench.asked(DOWNLOAD).await, 4);
    let (_, landed, failed) = bench.run(slug, seen).await?;
    assert_eq!(
        (landed, failed.len()),
        (0, 1),
        "only the failed one is owed"
    );
    Ok(())
}

#[tokio::test]
async fn a_run_asks_at_most_its_cap_of_earlier_editions() -> anyhow::Result<()> {
    let bench = Bench::new().await?;
    let slug = "employment_insurance_workplace";
    bench.page("15002150", NOW).await;
    let keys: Vec<String> = (0..6)
        .map(|n| format!("uddi:00000000-0000-4000-8000-1000000000{n:02}"))
        .collect();
    // The oldest edition, last in the list, was registered last.
    let days: Vec<String> = (0..6).map(|n| format!("2099-01-{:02}", 10 + n)).collect();
    let rows: Vec<(&str, &str)> = keys.iter().zip(&days).map(|(k, d)| (&**k, &**d)).collect();
    bench.list(&rows).await;
    let mut seen = nothing(slug);
    seen.note(&keys[5], FILE_ID, Utc::now()).await?;
    let dataset = &bench.spec.datasets[slug];
    let held = Bronze::new(
        &bench.spec,
        dataset,
        seen,
        &bench.ledger,
        &bench.storage,
        Utc::now(),
    );
    let sources = of_dataset(dataset)?;
    let http = Http::new(&bench.spec, &bench.portal.uri())?;
    let owed = sources[1].plan(&held, &http).await?;
    let owed: Vec<&str> = owed.iter().map(|task| task.0.as_str()).collect();
    let wanted = [4, 3, 2, 1].map(|n: usize| format!("{} 합성 파일_20990101", keys[n]));
    assert_eq!(owed, wanted);
    Ok(())
}

/// The files of 표준지공시지가 have no column of their year: each lands with the one its title gives, and none lands while
/// a title gives none or two give the same.
#[tokio::test]
async fn a_file_without_its_year_takes_it_from_the_title() -> anyhow::Result<()> {
    let slug = "standard_land_price";
    let bench = async |list: String| -> anyhow::Result<Bench> {
        let mut bench = Bench::new().await?;
        // Whether its earlier editions are asked today is the spec's matter.
        if let Some(Mode::Files(files)) = bench.spec.datasets.get_mut(slug).map(|d| &mut d.mode) {
            files.past_per_run = Some(1);
        }
        bench.page("15004246", NOW).await;
        bench.edition(NOW, FILE_ID, "01/01/2099").await;
        bench.file(FILE_ID, body(CSV)).await;
        Mock::given(path(EARLIER))
            .respond_with(ResponseTemplate::new(200).set_body_string(list))
            .mount(&bench.portal)
            .await;
        bench.edition(PAST_A, OTHER_ID, "20990101").await;
        bench.file(OTHER_ID, body("지번\n".as_bytes())).await;
        Ok(bench)
    };
    let list =
        |title: &str| earlier_list(&[(PAST_A, "2099-01-01")]).replace("합성 파일_20990101", title);

    let read = bench(list("합성 파일(2098)")).await?;
    let mut held = nothing(slug);
    let dataset = &read.spec.datasets[slug];
    held.note(&dataset.edition_id(FILE_ID), "held", Utc::now())
        .await?;
    let (seen, landed, failed) = read.run(slug, held).await?;
    assert_eq!((landed, failed), (2, Vec::new()));
    let (_, landed, failed) = read.run(slug, seen).await?;
    assert_eq!((landed, failed), (0, Vec::new()));
    let kept: Vec<_> = read
        .ledger
        .objects()?
        .iter()
        .map(|object| {
            ["edition_title", "edition_year", "earlier_edition"]
                .map(|name| object.request_params[name].clone())
        })
        .collect();
    assert_eq!(
        kept,
        [
            [json!("합성 파일_20990101"), json!(2099), JsonValue::Null],
            [json!("합성 파일(2098)"), json!(2098), json!(true)],
        ]
    );

    for (title, why) in [
        ("합성 파일", "gives no year"),
        ("2099년도 합성 파일", "are of the same year"),
    ] {
        let refused = bench(list(title)).await?;
        let (_, landed, failed) = refused.run(slug, nothing(slug)).await?;
        assert_eq!((landed, failed.len()), (1, 1), "{title}: {failed:?}");
        assert!(
            failed[0].contains(title) && failed[0].contains(why),
            "{failed:?}"
        );
    }
    Ok(())
}

#[test]
fn what_is_not_the_answer_is_refused() {
    assert!(read_edition(r#"{"status": "True"}"#).is_err());
    assert!(read_edition(r#"{"atchFileId": "../../etc"}"#).is_err());
    assert!(read_edition("<html>").is_err());
    assert!(read_current(r#"<input id="publicDataDetailPk" value="../../etc">"#).is_err());
    assert!(read_earlier("<html><body>점검 중</body></html>").is_err());
    assert!(read_earlier(&earlier_list(&[("../../etc", "2099-01-01")])).is_err());
    let untitled = earlier_list(&[(PAST_A, "2099-01-01")]).replace("합성 파일_20990101", " ");
    assert!(read_earlier(&untitled).is_err());
    let untitled = format!(r#"<input id="publicDataDetailPk" value="{NOW}">"#);
    assert!(read_current(&untitled).is_err());
    for answer in [
        "<html>",
        r#"{"totalCount": 1, "tableVO": {"colNmList": ["A"]}}"#,
        r#"{"totalCount": 1, "tableVO": {"svcTableNm": "../etc", "colNmList": ["A"]}}"#,
        r#"{"totalCount": 1, "tableVO": {"svcTableNm": "t", "colNmList": []}}"#,
        r#"{"tableVO": {"svcTableNm": "t", "colNmList": ["A"]}}"#,
    ] {
        assert!(read_columns(answer).is_err(), "{answer}");
    }
}

fn school(id: &str) -> JsonValue {
    json!({"SCHOOL_ID": id, "LNMADR": "합성도 합성시 가상동 1"})
}

#[tokio::test]
async fn a_pass_lands_only_when_its_rows_change() -> anyhow::Result<()> {
    let bench = Bench::new().await?;
    let rows = vec![school("S9999000001"), school("S9999000002")];
    bench
        .table("15021148", 2, std::slice::from_ref(&rows))
        .await;
    let slug = "school_location";
    let (seen, landed, failed) = bench.run(slug, nothing(slug)).await?;
    assert_eq!((landed, failed), (1, Vec::new()));
    // The edition is its rows, whatever order the pages give them in.
    let id = pass_id(&[rows[1].clone(), rows[0].clone()]);
    let item = format!("school-location-{}", id.replace('_', "-"));
    assert_eq!(seen.last_landed(), Some(item.as_str()));
    let object = bench.ledger.objects()?.remove(0);
    assert_eq!(object.request_params["pass"], json!(item));
    let key = object.object_key.as_str();
    assert!(key.starts_with("bronze/source=datagokr__school_location/school-location--sha256-"));
    let lines = unzipped(bench.root.path(), key)?
        .lines()
        .map(serde_json::from_str::<JsonValue>)
        .collect::<Result<Vec<_>, _>>()?;
    let kinds: Vec<_> = lines.iter().map(|line| line["kind"].clone()).collect();
    assert_eq!(kinds, [json!("columns"), json!("rows")]);
    assert_eq!(
        lines[0]["request"],
        json!([["pk", "15021148"], ["ext", "CSV"]])
    );
    assert_eq!(lines[1]["operation"], json!("stdData15021148"));
    let body = lines[1]["body"].as_str().context("a body")?;
    assert_eq!(serde_json::from_str::<Vec<JsonValue>>(body)?, rows);

    let (_, landed, failed) = bench.run(slug, seen).await?;
    assert_eq!((landed, failed), (0, Vec::new()));
    Ok(())
}

#[tokio::test]
async fn a_short_pass_or_a_table_past_its_cap_lands_nothing() -> anyhow::Result<()> {
    for (total, pages, why) in [
        (3, 1, "received 1 rows of the 3"),
        (30_001, 0, "the per-run cap"),
        (0, 0, "announces no rows"),
    ] {
        let bench = Bench::new().await?;
        let pages = vec![vec![school("S9999000001")]; pages];
        bench.table("15021148", total, &pages).await;
        let (_, landed, failed) = bench
            .run("school_location", nothing("school_location"))
            .await?;
        assert_eq!(landed, 0);
        assert!(failed[0].contains(why), "{failed:?}");
        assert!(bench.keys()?.is_empty());
    }
    Ok(())
}

/// Every row a landing writes, in full.
#[tokio::test]
async fn a_file_is_recorded_under_the_portals_file_id() -> anyhow::Result<()> {
    let bench = Bench::new().await?;
    bench.page("15116370", NOW).await;
    bench.edition(NOW, FILE_ID, "01/01/2099").await;
    bench.file(FILE_ID, body(b"synthetic,csv\n")).await;
    let slug = "highway_access_point";
    let (_, landed, failed) = bench.run(slug, nothing(slug)).await?;
    assert_eq!((landed, failed), (1, Vec::new()));
    let sha = "2283dafa5f901b6466bf9bba0f75b771298d316cb8d7463cf16a92bb94bb4949";
    let key = format!(
        "bronze/source=datagokr__highway_access_point/highway-access-point--sha256-{sha}.csv"
    );
    assert_eq!(
        std::fs::read(bench.root.path().join(&key))?,
        b"synthetic,csv\n"
    );
    assert_eq!(
        bench.ledger.one_landing()?,
        json!({
            "source": {
                "slug": "datagokr__highway_access_point",
                "name": "한국도로공사_출입시설 준공년도",
                "provider": "data.go.kr",
                "dataset_name": "highway_access_point",
                "base_url": "https://www.data.go.kr",
                "auth_kind": "NoAuth",
                "payload_format": "Csv",
                "collection_frequency": "checked daily, published irregularly",
                "is_active": true,
                "created_at": "2099-01-02T03:04:05Z",
                "updated_at": "2099-01-02T03:04:05Z",
                "version": 1,
            },
            "run": {
                "trigger": "Scheduled",
                "status": "Running",
                "request_params": {"operation": "fileData15116370", "objects": 1},
                "started_at": "2099-01-02T03:04:05Z",
                "logical_records_seen": 0,
                "objects_written": 0,
                "created_at": "2099-01-02T03:04:05Z",
                "updated_at": "2099-01-02T03:04:05Z",
                "version": 1,
            },
            "object": {
                "source_partition_key": "operation=fileData15116370/provider_file_id=highway-access-point",
                "source_identity_key": "provider_file_id=highway-access-point",
                "dedupe_key": format!(
                    "datagokr__highway_access_point:provider_file_id=highway-access-point:sha256={sha}"
                ),
                "request_params": {
                    "operation": "fileData15116370",
                    "provider_file_period": null,
                    "provider_snapshot_date": "2099-01-02",
                    "provider_file_id": "highway-access-point",
                    "provider_file_name": "highway-access-point.csv",
                    "provider_updated_at": null,
                    "raw_preserved": true,
                    "edition_title": "합성 파일_20990101",
                },
                "object_key": key,
                "checksum_sha256": sha,
                "content_type": "text/csv",
                "size_bytes": 14,
                "collected_at": "2099-01-02T03:04:05Z",
                "snapshot_period": "2099-01",
                "snapshot_date": "2099-01-02",
                "snapshot_granularity": "Day",
                "snapshot_basis": "ProviderSnapshotDate",
                "provider_file_id": "highway-access-point-file-000000000000001",
                "provider_file_name": "highway-access-point-file-000000000000001.csv",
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
    Ok(())
}
