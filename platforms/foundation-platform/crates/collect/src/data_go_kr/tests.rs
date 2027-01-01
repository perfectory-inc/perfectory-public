use foundation_publisher_core::provider_outcome::{is_blocked, is_stop};
use outbound_http_infrastructure::LOSSES_BEFORE_UNREACHABLE;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::sources;

const PATH: &str = "/SyntheticSvc/getSynthetic";

fn codes() -> ResultCodes {
    ResultCodes {
        ok: "00".to_owned(),
        no_data: "03".to_owned(),
    }
}

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

fn api() -> OpenApi {
    OpenApi::new(
        PATH,
        codes(),
        "the-key".to_owned(),
        [("_type", "json".to_owned())],
    )
}

fn http(server: &MockServer) -> Http {
    let (spec, _) = sources::named("real-transaction-open-api").unwrap();
    Http::new(&spec, &server.uri()).unwrap()
}

/// Asks two rows a page, and returns the lines beside what came of it.
async fn asked(api: &OpenApi, server: &MockServer) -> (Vec<String>, anyhow::Result<Whole>) {
    let mut lines = Vec::new();
    let params = [("LAWD_CD", "99001".to_owned())];
    let now = at("2099-01-01T00:00:00Z");
    let whole = api.pages(&params, 2, now, &http(server), &mut lines).await;
    (lines, whole)
}

fn no_data() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(
        json!({"response": {"header": {"resultCode": "03", "resultMsg": "NO_DATA"}}}),
    )
}

#[test]
fn the_gateway_s_volume_answers_slow_down_or_stop_for_the_day() -> anyhow::Result<()> {
    let per_second = json!({"header": {"resultCode": "23", "resultMsg": "LIMITED_NUMBER_OF_SERVICE_REQUESTS_PER_SECOND_EXCEEDS_ERROR"}}).to_string();
    assert_eq!(
        gateway_throttle(200, &per_second),
        Some(SlowDown::ProviderCode("23".to_owned()))
    );
    let timeout = json!({"response": {"header": {"resultCode": "05"}}}).to_string();
    assert_eq!(
        gateway_throttle(200, &timeout),
        Some(SlowDown::ProviderCode("05".to_owned()))
    );
    assert_eq!(
        gateway_throttle(503, ""),
        Some(SlowDown::ServiceUnavailable)
    );
    // HTTP 429 is the day's quota only when it says so; any other 429 slows down, whatever the
    // rate-limit fields say (2026-12-02: `limit 35, remaining 0` was a window, not the day).
    assert_eq!(gateway_throttle(429, "API token quota exceeded"), None);
    assert_eq!(gateway_throttle(429, ""), Some(SlowDown::TooManyRequests));
    assert_eq!(
        gateway_throttle(429, "API rate limit exceeded"),
        Some(SlowDown::TooManyRequests)
    );
    // The gateway's own refusal in JSON (`_type=json`, measured 2026-12-04 with HTTP 429): code 23 slows down,
    // code 22 is the day's quota, never waited out.
    let gateway = |code: &str| {
        json!({"OpenAPI_ServiceResponse": {"cmmMsgHeader": {"returnReasonCode": code}}}).to_string()
    };
    assert_eq!(
        gateway_throttle(429, &gateway("23")),
        Some(SlowDown::ProviderCode("23".to_owned()))
    );
    assert_eq!(gateway_throttle(429, &gateway("22")), None);
    let quota_xml = "<OpenAPI_ServiceResponse><cmmMsgHeader><returnAuthMsg>LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR</returnAuthMsg><returnReasonCode>22</returnReasonCode></cmmMsgHeader></OpenAPI_ServiceResponse>";
    assert_eq!(gateway_throttle(200, quota_xml), None);
    let quota_named_only = "<OpenAPI_ServiceResponse><cmmMsgHeader><returnAuthMsg>LIMITED_NUMBER_OF_SERVICE_REQUESTS_PER_SECOND_EXCEEDS_ERROR</returnAuthMsg></cmmMsgHeader></OpenAPI_ServiceResponse>";
    assert_eq!(
        gateway_throttle(200, quota_named_only),
        Some(SlowDown::ProviderCode("23".to_owned()))
    );
    // Data is never read as the gateway's code: a 00 answer whose rows hold an error name is rows.
    let rows_naming_codes = json!({"header": {"resultCode": "00"}, "body": {"items": {"item": [{"cltrNm": "LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR LIMITED_NUMBER_OF_SERVICE_REQUESTS_PER_SECOND_EXCEEDS_ERROR"}]}, "totalCount": 1}}).to_string();
    assert_eq!(gateway_throttle(200, &rows_naming_codes), None);
    assert!(matches!(
        read_answer(&codes(), 200, &rows_naming_codes),
        Ok(Answer::Rows { .. })
    ));
    Ok(())
}

/// A key the gateway does not serve, or an address it blocks, ends the run: it neither slows down to try again later nor
/// reads as an answer without rows.
#[test]
fn a_refused_key_or_address_is_a_refusal_in_every_envelope() {
    for code in GATEWAY_REFUSALS {
        let reason = json!({"cmmMsgHeader": {"returnReasonCode": code}});
        for said in [
            json!({"header": {"resultCode": code, "resultMsg": "SYNTHETIC_ERROR"}}).to_string(),
            json!({"result": {"resultCode": code}}).to_string(),
            json!({ "OpenAPI_ServiceResponse": reason }).to_string(),
            format!("<OpenAPI_ServiceResponse><cmmMsgHeader><returnReasonCode>{code}</returnReasonCode></cmmMsgHeader></OpenAPI_ServiceResponse>"),
        ] {
            assert_eq!(gateway_throttle(200, &said), None, "{said}");
            let read = read_answer(&codes(), 200, &said);
            assert!(read.is_err_and(|error| is_blocked(&error)), "{said}");
        }
    }
    for status in [401, 403, 407] {
        let read = read_answer(&codes(), status, "Unauthorized");
        assert!(read.is_err_and(|error| is_blocked(&error)), "{status}");
    }
    // What it says of the request, or of itself, is no refusal of who asks.
    for code in ["01", "11", "12", "99"] {
        let said = json!({"header": {"resultCode": code}}).to_string();
        let read = read_answer(&codes(), 200, &said);
        assert!(read.is_err_and(|error| !is_stop(&error)), "{said}");
    }
}

#[test]
fn an_answer_is_rows_empty_quota_or_refused() -> anyhow::Result<()> {
    let two = json!({"header": {"resultCode": "00"}, "body": {"items": {"item": [{"n": 1}, {"n": 2}]}, "totalCount": 2}}).to_string();
    assert_eq!(
        read_answer(&codes(), 200, &two)?,
        Answer::Rows {
            items: vec![json!({"n": 1}), json!({"n": 2})],
            total: 2
        }
    );
    // One item arrives as an object, not an array.
    let one = json!({"header": {"resultCode": "00"}, "body": {"items": {"item": {"n": 1}}, "totalCount": "1"}});
    assert_eq!(
        read_answer(&codes(), 200, &one.to_string())?,
        Answer::Rows {
            items: vec![json!({"n": 1})],
            total: 1
        }
    );
    assert_eq!(
        read_answer(&codes(), 200, r#"{"header": {"resultCode": "03"}}"#)?,
        Answer::NoData
    );
    assert_eq!(
        read_answer(&codes(), 429, "API token quota exceeded")?,
        Answer::QuotaRefused
    );
    let quota = json!({"header": {"resultCode": "22", "resultMsg": "LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR"}});
    assert_eq!(
        read_answer(&codes(), 200, &quota.to_string())?,
        Answer::QuotaRefused
    );
    // A missing parameter, an unregistered key (XML) and a server error must never read as "no items".
    let missing = json!({"result": {"resultCode": "11", "resultMsg": "NO_MANDATORY_REQUEST_PARAMETERS_ERROR"}});
    assert!(read_answer(&codes(), 200, &missing.to_string()).is_err());
    assert!(read_answer(&codes(), 200, "<OpenAPI_ServiceResponse><returnAuthMsg>SERVICE_KEY_IS_NOT_REGISTERED_ERROR</returnAuthMsg></OpenAPI_ServiceResponse>").is_err());
    assert!(read_answer(&codes(), 500, "").is_err());
    Ok(())
}

#[test]
fn a_quota_comes_back_at_the_next_korean_midnight() {
    // 15:00 UTC is midnight in Korea.
    assert_ne!(
        kst_date(at("2099-01-01T14:59:59Z")),
        kst_date(at("2099-01-01T15:00:00Z"))
    );
    assert_eq!(
        quota_reset(at("2026-12-03T02:04:00Z")),
        at("2026-12-03T15:00:00Z")
    );
    assert_eq!(
        quota_reset(at("2026-12-03T15:00:00Z")),
        at("2026-12-04T15:00:00Z")
    );
}

#[tokio::test]
async fn an_ask_is_whole_only_when_its_pages_hold_the_count_the_provider_gave() -> anyhow::Result<()>
{
    // Each page: its rows and the count told, or `None` for 03.
    let cases: [(&str, &[Option<(usize, u64)>], bool); 6] = [
        ("whole", &[Some((2, 3)), Some((1, 3))], true),
        ("no rows", &[None], true),
        ("no data after the first page", &[Some((2, 3)), None], false),
        ("an empty page", &[Some((2, 3)), Some((0, 3))], false),
        ("a row came", &[Some((2, 3)), Some((2, 4))], false),
        ("a row went", &[Some((2, 4)), Some((1, 3))], false),
    ];
    for (name, pages, whole) in cases {
        let server = MockServer::start().await;
        for (number, page) in (1..).zip(pages) {
            let answer = page.map_or_else(no_data, |(count, total)| {
                ResponseTemplate::new(200).set_body_json(json!({"response": {
                    "header": {"resultCode": "00", "resultMsg": "OK"},
                    "body": {"items": {"item": vec![json!({}); count]}, "totalCount": total}}}))
            });
            Mock::given(method("GET"))
                .and(path(PATH))
                .and(query_param("serviceKey", "the-key"))
                .and(query_param("_type", "json"))
                .and(query_param("LAWD_CD", "99001"))
                .and(query_param("numOfRows", "2"))
                .and(query_param("pageNo", number.to_string()))
                .respond_with(answer)
                .mount(&server)
                .await;
        }
        let (lines, came) = asked(&api(), &server).await;
        assert_eq!(came.is_ok(), whole, "{name}: {came:?}");
        assert_eq!(lines.len(), pages.len(), "{name}");
        assert!(lines.iter().all(|line| !line.contains("the-key")), "{name}");
        let line: JsonValue = serde_json::from_str(&lines[0])?;
        assert_eq!(line["operation"], "getSynthetic", "{name}");
        assert_eq!(
            line["request"],
            json!({"LAWD_CD": "99001", "pageNo": "1", "numOfRows": "2"}),
            "{name}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_list_whose_count_moved_is_read_again_from_its_first_page() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    // The first page of the first pass, then a list that holds still.
    for (page, count, total, times) in [("1", 2, 4, Some(1)), ("1", 2, 3, None), ("2", 1, 3, None)]
    {
        let answer = ResponseTemplate::new(200).set_body_json(json!({"response": {
            "header": {"resultCode": "00", "resultMsg": "OK"},
            "body": {"items": {"item": vec![json!({}); count]}, "totalCount": total}}}));
        let mock = Mock::given(method("GET"))
            .and(query_param("pageNo", page))
            .respond_with(answer);
        match times {
            Some(times) => mock.up_to_n_times(times).mount(&server).await,
            None => mock.mount(&server).await,
        }
    }
    let (lines, came) = asked(&api(), &server).await;
    came?;
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains("\\\"totalCount\\\":3"));
    Ok(())
}

#[tokio::test]
async fn a_429_is_waited_out_past_the_backoff_and_the_quota_answer_stops_the_source() {
    // 2026-12-03 run f3b55462 failed whole on an HTTP 429 `TooManyRequests`: the key's limit of a second, shared with
    // whoever else asks with it. It is waited out for as long as it lasts.
    let server = MockServer::start().await;
    let refused = DATA_GO_KR.max_attempts * 7 + 1;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).set_body_string("TooManyRequests"))
        .up_to_n_times(u64::from(refused))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(no_data())
        .with_priority(10)
        .mount(&server)
        .await;
    let api = api();
    let (lines, came) = asked(&api, &server).await;
    assert!(came.is_ok(), "{came:?}");
    assert_eq!(lines.len(), 1);
    assert_eq!(api.rate.requests(), u64::from(refused) + 1);

    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).set_body_string("API token quota exceeded"))
        .mount(&server)
        .await;
    let error = asked(&api, &server).await.1.unwrap_err();
    assert!(is_stop(&error), "{error:#}");
    assert_eq!(api.rate.requests(), u64::from(refused) + 2);
}

#[tokio::test]
async fn an_unreachable_api_is_asked_nothing_more() {
    let api = api();
    for _ in 0..LOSSES_BEFORE_UNREACHABLE {
        api.rate.throttled(SlowDown::ConnectionLost, None);
    }
    let error = asked(&api, &MockServer::start().await).await.1.unwrap_err();
    assert!(is_stop(&error), "{error:#}");
    assert_eq!(api.rate.requests(), 0);
}
