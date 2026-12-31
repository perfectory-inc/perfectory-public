use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

use super::*;
use crate::sources;
use foundation_publisher_core::provider_outcome::is_blocked;

fn list() -> JsonValue {
    json!([
        {"dsSch": [{"PAN_ST_DT": "20990101", "PAGE": "1", "PG_SZ": "100"}]},
        {"resHeader": [{"SS_CODE": "Y", "RS_DTTM": "20990102000000"}],
         "dsList": [
            {"PAN_ID": "9999999902", "PAN_NM": "가상 산업시설용지 공급 공고", "UPP_AIS_TP_CD": "01", "AIS_TP_CD": "99", "SPL_INF_TP_CD": "999", "CCR_CNNT_SYS_DS_CD": "99", "PAN_SS": "공고중", "ALL_CNT": "2"},
            {"PAN_ID": "9999999901", "PAN_NM": "가상 지원시설용지 공급 공고", "UPP_AIS_TP_CD": "01", "SPL_INF_TP_CD": "999", "CCR_CNNT_SYS_DS_CD": "99", "ALL_CNT": "2"}
         ]}
    ])
}

#[test]
fn an_answer_lists_its_notices_and_a_detail_its_files() -> anyhow::Result<()> {
    let page = page(list().to_string(), 1, 100)?;
    let ids: Vec<_> = page.rows.iter().map(|post| post.id.as_str()).collect();
    assert_eq!(ids, ["9999999902", "9999999901"]);
    assert_eq!((page.total, page.last), (Some(2), true));
    let first = [
        ("SPL_INF_TP_CD", "999"),
        ("CCR_CNNT_SYS_DS_CD", "99"),
        ("PAN_ID", "9999999902"),
        ("UPP_AIS_TP_CD", "01"),
        ("AIS_TP_CD", "99"),
    ];
    assert_eq!(
        asked(&page.rows[0])?,
        first.map(|(name, value)| (name, value.to_owned()))
    );
    assert_eq!(asked(&page.rows[1])?.len(), 4);
    let refused = json!([{"resHeader": [{"SS_CODE": "N"}]}]).to_string();
    assert!(super::page(refused, 1, 100).is_err());

    let detail = json!([
        {"dsSch": [{"PAN_ID": "9999999902"}]},
        {"dsAhflInfo": [
            {"CMN_AHFL_NM": "가상공고문.pdf", "AHFL_URL": "https://apply.lh.or.kr/lhapply/lhFile.do?fileid=99999901"},
            {"CMN_AHFL_NM": "다른곳.pdf", "AHFL_URL": "https://elsewhere.example.invalid/f?fileid=1"}
         ],
         "resHeader": [{"SS_CODE": "Y"}]}
    ]);
    let files = files(&detail);
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].said["provider_file_id"], "99999901");
    // Said, never asked: an answer cannot send the collector to another host.
    let (spec, _) = sources::named("lh")?;
    let http = Http::new(&spec, &spec.base_url)?;
    let served = files.iter().map(|file| file.url.as_deref());
    let served: Vec<_> = served
        .map(|url| url.is_some_and(|url| http.serves(url)))
        .collect();
    assert_eq!(served, [true, false]);
    Ok(())
}

#[tokio::test]
async fn a_service_the_account_has_not_applied_for_refuses_the_collector() -> anyhow::Result<()> {
    let site = MockServer::start().await;
    Mock::given(path("/lhLeaseNoticeInfo1/lhLeaseNoticeInfo1"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<OpenAPI_ServiceResponse><cmmMsgHeader><returnAuthMsg>SERVICE_KEY_IS_NOT_REGISTERED_ERROR</returnAuthMsg></cmmMsgHeader></OpenAPI_ServiceResponse>"))
        .mount(&site)
        .await;
    let (spec, _) = sources::named("lh")?;
    let posts = spec.datasets["korea_land_housing_land_notice_detail"].posts()?;
    let board = Lh {
        posts: posts.clone(),
        key: "the-key".to_owned(),
        today: "20990102".to_owned(),
        rate: ProviderRate::new("lh"),
    };
    let http = Http::new(&spec, &site.uri())?;
    let error = board.page(1, &http).await.err().context("a refusal")?;
    assert!(is_blocked(&error), "{error:#}");
    assert!(!format!("{error:#}").contains("the-key"));
    Ok(())
}
