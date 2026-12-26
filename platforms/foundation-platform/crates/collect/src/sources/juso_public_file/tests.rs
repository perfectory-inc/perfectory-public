use foundation_outbox::FileObjectStorage;
use wiremock::{
    matchers::{body_partial_json, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::{bronze::Bronze, recording_ledger::RecordingLedger, run::collect, seen::Seen, sources};

// Synthetic only: made-up bytes with no real rows (public repository).
const SLUG: &str = "road_address_korean_full";
const ZIP: &[u8] = b"PK\x03\x04synthetic";

/// A month of the list as the site writes it, `out` when its file is.
fn month(month: &str, out: bool) -> serde_json::Value {
    let name = |text: String| out.then_some(text);
    json!({
        "crtrYm": month, "fileTypeNm": "ALLRNADR_KOR", "ctpvClsfCd": "00", "fileSz": null,
        "isExist": if out { "Y" } else { "N" },
        "fileNm": name(format!("{month}_합성 전체분.zip")),
        "tmprFileNm": name(format!("SYNTHETIC_{month}.zip")),
    })
}

/// What the site lists for `year`.
async fn lists(site: &MockServer, year: i32, months: &[serde_json::Value]) {
    Mock::given(method("POST"))
        .and(path(LIST))
        .and(body_partial_json(
            json!({"rtlDtaDtlSn": "1", "year": year.to_string(), "expand": "Y"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"status": 200, "results": {"allMonthFileList": months, "dayFileList": []}}),
        ))
        .mount(site)
        .await;
}

#[tokio::test]
async fn the_newest_month_out_lands_once_though_the_new_year_has_none() -> anyhow::Result<()> {
    let site = MockServer::start().await;
    let year = kst_date(Utc::now()).year();
    let newest = format!("{}11", year - 1);
    lists(&site, year, &[month(&format!("{year}01"), false)]).await;
    let last_year = [
        month(&format!("{}10", year - 1), true),
        month(&newest, true),
        month(&format!("{}12", year - 1), false),
    ];
    lists(&site, year - 1, &last_year).await;
    Mock::given(method("GET"))
        .and(path(DOWNLOAD))
        .and(query_param("regYmd", (year - 1).to_string()))
        .and(query_param("reqType", "ALLRNADR_KOR"))
        .and(query_param("ctprvnCd", "00"))
        .and(query_param("stdde", &newest))
        .and(query_param("fileName", format!("{newest}_합성 전체분.zip")))
        .and(query_param(
            "realFileName",
            format!("SYNTHETIC_{newest}.zip"),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(ZIP))
        .expect(1)
        .mount(&site)
        .await;

    let (spec, _) = sources::named("juso-public-file")?;
    let dataset = &spec.datasets[SLUG];
    let root = tempfile::tempdir()?;
    let (ledger, storage) = (
        RecordingLedger::default(),
        FileObjectStorage::new(root.path())?,
    );
    let http = Http::new(&spec, &site.uri())?;
    let mut seen = Seen::nothing(&spec.bronze_source(dataset)?);
    for landed in [1, 0] {
        let mut out = Bronze::new(&spec, dataset, seen, &ledger, &storage, Utc::now());
        let failed = collect(&of_dataset(dataset)?, &http, &mut out).await;
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!(out.landed(), landed);
        seen = out.seen;
    }
    let keys: Vec<_> = ledger
        .objects()?
        .iter()
        .map(|object| object.object_key.as_str().to_owned())
        .collect();
    assert_eq!(keys.len(), 1);
    assert!(keys[0].starts_with(
        "bronze/source=jusogokr__road_address_korean_full/road-address-korean-full--sha256-"
    ));
    Ok(())
}

#[tokio::test]
async fn a_list_with_no_file_out_is_refused() -> anyhow::Result<()> {
    let site = MockServer::start().await;
    let year = kst_date(Utc::now()).year();
    for year in [year, year - 1] {
        lists(&site, year, &[month(&format!("{year}01"), false)]).await;
    }
    let (spec, _) = sources::named("juso-public-file")?;
    let shelf = Months { pk: "1".to_owned() };
    let refused = shelf.current(&Http::new(&spec, &site.uri())?).await.err();
    assert!(refused.is_some_and(|error| error.to_string().contains("no month")));
    Ok(())
}
