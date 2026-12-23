use std::{collections::BTreeSet, io::Read as _};

use chrono::{DateTime, Utc};
use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_outbox::ObjectStorageService;
use serde_json::{json, Value};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::{
    close_vanished, collect, item_key, item_pass_due, kst14, kst14_of, kst_date, listed_of,
    owed_details, persist, prune_media_memo, read_answer, settle_details, source_contract, Answer,
    Api, Coverage, Fetcher, ItemKey, ItemMark, LineOutcome, Listed, MediaRef, State, MEDIA_FIELDS,
    PREFIX,
};
use outbound_http_infrastructure::SlowDown;

// Synthetic only: no real item numbers, PNUs or addresses (public repository).
const KEY: &str = "synthetic-service-key-never-stored";

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .map(|value| value.with_timezone(&Utc))
        .unwrap_or_default()
}

fn rows(items: &[Value]) -> Value {
    json!({
        "header": {"resultCode": "00", "resultMsg": "NORMAL_CODE"},
        "body": {"items": {"item": items}, "totalCount": items.len(), "pageNo": 1}
    })
}

fn no_data() -> Value {
    json!({"result": {"resultCode": "03", "resultMsg": "NODATA_ERROR"}})
}

fn item(cltr: &str, condition: i64) -> Value {
    json!({"cltrMngNo": cltr, "pbctCdtnNo": condition, "ltnoPnu": "9999999999100010000", "pbctStatCd": "0001"})
}

fn key(cltr: &str, condition: i64) -> ItemKey {
    ItemKey {
        cltr_mng_no: cltr.to_owned(),
        pbct_cdtn_no: condition,
    }
}

#[test]
fn the_contract_states_no_spacing_and_no_bound_of_our_own() -> anyhow::Result<()> {
    let contract = source_contract()?;
    // Each API's rate follows the provider's answers and its whole quota is ours.
    let raw: Value = serde_json::from_str(super::CONTRACT_JSON)?;
    for key in ["request_spacing_ms", "daily_call_limit_per_api"] {
        assert!(raw.get(key).is_none(), "{key} is back in the contract");
    }
    assert!(
        contract.base_url.starts_with("https://"),
        "plain HTTP times out"
    );
    assert!(!super::CONTRACT_JSON.contains("serviceKey="));
    Ok(())
}

#[test]
fn the_gateway_s_volume_answers_slow_down_or_stop_for_the_day() -> anyhow::Result<()> {
    let per_second = json!({"header": {"resultCode": "23", "resultMsg": "LIMITED_NUMBER_OF_SERVICE_REQUESTS_PER_SECOND_EXCEEDS_ERROR"}}).to_string();
    assert_eq!(
        super::gateway_throttle(200, &per_second),
        Some(SlowDown::ProviderCode("23".to_owned()))
    );
    let timeout = json!({"response": {"header": {"resultCode": "05"}}}).to_string();
    assert_eq!(
        super::gateway_throttle(200, &timeout),
        Some(SlowDown::ProviderCode("05".to_owned()))
    );
    assert_eq!(
        super::gateway_throttle(503, ""),
        Some(SlowDown::ServiceUnavailable)
    );
    // HTTP 429 is the day's quota only when it says so; any other 429 slows down, whatever the
    // rate-limit fields say (2026-12-02: `limit 35, remaining 0` was a window, not the day).
    assert_eq!(
        super::gateway_throttle(429, "API token quota exceeded"),
        None
    );
    assert_eq!(
        super::gateway_throttle(429, ""),
        Some(SlowDown::TooManyRequests)
    );
    assert_eq!(
        super::gateway_throttle(429, "API rate limit exceeded"),
        Some(SlowDown::TooManyRequests)
    );
    // The gateway's own refusal in JSON (`_type=json`, measured 2026-12-04 with HTTP 429): code 23 slows down,
    // code 22 is the day's quota, never waited out.
    let gateway = |code: &str| {
        json!({"OpenAPI_ServiceResponse": {"cmmMsgHeader": {"returnReasonCode": code}}}).to_string()
    };
    assert_eq!(
        super::gateway_throttle(429, &gateway("23")),
        Some(SlowDown::ProviderCode("23".to_owned()))
    );
    assert_eq!(super::gateway_throttle(429, &gateway("22")), None);
    let quota_xml = "<OpenAPI_ServiceResponse><cmmMsgHeader><returnAuthMsg>LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR</returnAuthMsg><returnReasonCode>22</returnReasonCode></cmmMsgHeader></OpenAPI_ServiceResponse>";
    assert_eq!(super::gateway_throttle(200, quota_xml), None);
    let quota_named_only = "<OpenAPI_ServiceResponse><cmmMsgHeader><returnAuthMsg>LIMITED_NUMBER_OF_SERVICE_REQUESTS_PER_SECOND_EXCEEDS_ERROR</returnAuthMsg></cmmMsgHeader></OpenAPI_ServiceResponse>";
    assert_eq!(
        super::gateway_throttle(200, quota_named_only),
        Some(SlowDown::ProviderCode("23".to_owned()))
    );
    // Data is never read as the gateway's code: a 00 answer whose rows hold an error name is rows.
    let rows_naming_codes = json!({"header": {"resultCode": "00"}, "body": {"items": {"item": [{"cltrNm": "LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR LIMITED_NUMBER_OF_SERVICE_REQUESTS_PER_SECOND_EXCEEDS_ERROR"}]}, "totalCount": 1}}).to_string();
    assert_eq!(super::gateway_throttle(200, &rows_naming_codes), None);
    assert!(matches!(
        read_answer(&source_contract()?.result_codes, 200, &rows_naming_codes),
        Ok(Answer::Rows { .. })
    ));
    // A blocked address (29) is neither: it fails the run, it never slows down to try again later.
    let blocked = json!({"header": {"resultCode": "29", "resultMsg": "BLACKLIST_IP_ACCESS_ERROR"}})
        .to_string();
    assert_eq!(super::gateway_throttle(200, &blocked), None);
    Ok(())
}

#[test]
fn an_answer_is_rows_empty_quota_or_refused() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let two = rows(&[item("A-1", 1), item("A-2", 2)]).to_string();
    assert_eq!(
        read_answer(&contract.result_codes, 200, &two)?,
        Answer::Rows {
            items: vec![item("A-1", 1), item("A-2", 2)],
            total: 2
        }
    );
    // One item arrives as an object, not an array.
    let one = json!({"header": {"resultCode": "00"}, "body": {"items": {"item": item("A-1", 1)}, "totalCount": "1"}});
    assert_eq!(
        read_answer(&contract.result_codes, 200, &one.to_string())?,
        Answer::Rows {
            items: vec![item("A-1", 1)],
            total: 1
        }
    );
    assert_eq!(
        read_answer(&contract.result_codes, 200, &no_data().to_string())?,
        Answer::NoData
    );
    assert_eq!(
        read_answer(&contract.result_codes, 429, "API token quota exceeded")?,
        Answer::QuotaRefused
    );
    let quota = json!({"header": {"resultCode": "22", "resultMsg": "LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR"}});
    assert_eq!(
        read_answer(&contract.result_codes, 200, &quota.to_string())?,
        Answer::QuotaRefused
    );
    let blocked = json!({"header": {"resultCode": "29", "resultMsg": "BLACKLIST_IP_ACCESS_ERROR"}});
    assert!(read_answer(&contract.result_codes, 200, &blocked.to_string()).is_err());
    // A missing parameter, an unregistered key (XML) and a server error must never read as "no items".
    let missing = json!({"result": {"resultCode": "11", "resultMsg": "NO_MANDATORY_REQUEST_PARAMETERS_ERROR"}});
    assert!(read_answer(&contract.result_codes, 200, &missing.to_string()).is_err());
    assert!(read_answer(&contract.result_codes, 200, "<OpenAPI_ServiceResponse><returnAuthMsg>SERVICE_KEY_IS_NOT_REGISTERED_ERROR</returnAuthMsg></OpenAPI_ServiceResponse>").is_err());
    assert!(read_answer(&contract.result_codes, 500, "").is_err());
    Ok(())
}

#[test]
fn a_closed_item_is_owed_once_and_the_first_pass_closes_nothing() {
    let first = at("2099-01-01T00:00:00Z");
    let mut state = State::default();
    let opened = BTreeSet::from([key("A-1", 1), key("A-2", 2)]);
    assert_eq!(close_vanished(&mut state, opened, first), 0);
    let second = at("2099-01-01T03:00:00Z");
    assert_eq!(
        close_vanished(&mut state, BTreeSet::from([key("A-2", 2)]), second),
        1
    );
    assert_eq!(state.pending_results[0].key, key("A-1", 1));
    // Still absent on the next pass: already owed, not owed twice.
    assert_eq!(
        close_vanished(&mut state, BTreeSet::from([key("A-2", 2)]), second),
        0
    );
    assert_eq!(state.pending_results.len(), 1);
}

#[test]
fn the_budget_day_is_the_korean_day() {
    // 15:00 UTC is midnight in Korea.
    assert_ne!(
        kst_date(at("2099-01-01T14:59:59Z")),
        kst_date(at("2099-01-01T15:00:00Z"))
    );
    let mut state = State::default();
    state.roll_budget(at("2099-01-01T14:00:00Z"));
    state.budget.calls.insert("item_list".to_owned(), 999);
    state.roll_budget(at("2099-01-01T14:30:00Z"));
    assert_eq!(state.budget.calls.get("item_list"), Some(&999));
    state.roll_budget(at("2099-01-01T15:00:00Z"));
    assert!(state.budget.calls.is_empty());
}

#[test]
fn an_item_key_needs_both_numbers() -> anyhow::Result<()> {
    assert_eq!(
        item_key(&json!({"cltrMngNo": " A-1 ", "pbctCdtnNo": "7"}))?,
        key("A-1", 7)
    );
    assert!(item_key(&json!({"cltrMngNo": "A-1"})).is_err());
    assert!(item_key(&json!({"cltrMngNo": "", "pbctCdtnNo": 1})).is_err());
    Ok(())
}

/// A provider that answers 03 to everything except the mocks mounted before it.
async fn provider(items_first: &[Value]) -> anyhow::Result<MockServer> {
    let server = MockServer::start().await;
    let contract = source_contract()?;
    Mock::given(method("GET"))
        .and(path(contract.item_list.path.clone()))
        .and(query_param("prptDivCd", "0007"))
        .and(query_param("pvctTrgtYn", "N"))
        .and(query_param("serviceKey", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows(items_first)))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(contract.item_bid_result.path.clone()))
        .and(query_param("cltrMngNo", "A-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows(&[
            json!({"cltrMngNo": "A-1", "pbctCdtnNo": 1, "pbctStatCd": "0010", "scfbAmt": 1000}),
        ])))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(no_data()))
        .with_priority(10)
        .mount(&server)
        .await;
    Ok(server)
}

#[tokio::test]
async fn a_round_that_leaves_the_list_gets_its_result_asked_once() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let mut state = State::default();

    let first_run = at("2099-01-01T00:00:00Z");
    let server = provider(&[item("A-1", 1), item("A-2", 2)]).await?;
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let report = collect(&contract, &mut fetcher, &mut state, first_run).await?;
    assert!(report.item_pass_complete);
    assert_eq!(report.open_items, Some(2));
    assert_eq!(report.closed_items, 0);
    // Every list API wrote lines; none of them holds the key.
    for api in [
        Api::AnnouncementList,
        Api::AnnouncementBidResultList,
        Api::ItemList,
    ] {
        let lines = fetcher.lines.get(&api).map_or(0, Vec::len);
        assert!(lines > 0, "{}", api.name());
    }
    assert!(fetcher
        .lines
        .values()
        .flatten()
        .all(|line| !line.contains(KEY)));
    let item_calls =
        contract.property_codes().len() * contract.item_list.private_contract_flags.len();
    assert_eq!(
        state.budget.calls.get("item_list").copied(),
        Some(u32::try_from(item_calls)?)
    );

    // An hour later the item list is not due; three hours later it is, and A-1 has closed.
    assert!(!item_pass_due(
        &contract,
        &state,
        at("2099-01-01T01:00:00Z")
    ));
    let later = at("2099-01-01T03:00:00Z");
    assert!(item_pass_due(&contract, &state, later));
    let server = provider(&[item("A-2", 2)]).await?;
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let report = collect(&contract, &mut fetcher, &mut state, later).await?;
    assert_eq!(report.closed_items, 1);
    assert_eq!(report.results_received, 1);
    assert!(state.pending_results.is_empty());
    assert_eq!(
        fetcher.lines.get(&Api::ItemBidResult).map_or(0, Vec::len),
        1
    );
    Ok(())
}

/// A provider whose item list of one combination is `pages`, each its answer: (items, the count told),
/// or `None` for 03. Everything else answers 03.
async fn paged_provider(pages: &[Option<(&[i64], u64)>]) -> anyhow::Result<MockServer> {
    let server = MockServer::start().await;
    let contract = source_contract()?;
    for (number, page) in (1..).zip(pages) {
        let body = page.map_or_else(no_data, |(conditions, total)| {
            let mut body = rows(&conditions.iter().map(|n| item("A", *n)).collect::<Vec<_>>());
            body["body"]["totalCount"] = json!(total);
            body
        });
        Mock::given(method("GET"))
            .and(path(contract.item_list.path.clone()))
            .and(query_param("prptDivCd", "0007"))
            .and(query_param("pvctTrgtYn", "N"))
            .and(query_param("pageNo", number.to_string()))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .with_priority(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(no_data()))
        .with_priority(10)
        .mount(&server)
        .await;
    Ok(server)
}

#[tokio::test]
async fn a_pass_short_of_the_provider_s_count_fails_and_closes_nothing() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let now = at("2099-01-01T00:00:00Z");
    let open = BTreeSet::from([key("A", 1), key("A", 2), key("A", 3)]);
    let first: (&[i64], u64) = (&[1, 2], 3);
    let cases: [(&str, &[Option<(&[i64], u64)>], bool); 7] = [
        ("whole", &[Some(first), Some((&[3], 3))], true),
        (
            "a new item came in front",
            &[Some(first), Some((&[2, 3], 4))],
            true,
        ),
        ("nothing at all", &[None], true),
        ("an empty page", &[Some(first), Some((&[], 3))], false),
        ("no data after the first page", &[Some(first), None], false),
        ("an empty first page of three", &[Some((&[], 3))], false),
        // 1 ended after the first page, so 3 moved up onto it: two items are on the pages, and two counted.
        ("an item went", &[Some(first), Some((&[], 2))], false),
    ];
    for (name, pages, whole) in cases {
        let server = paged_provider(pages).await?;
        let mut state = State {
            open_items: Some(open.clone()),
            ..State::default()
        };
        let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
        let pass = collect(&contract, &mut fetcher, &mut state, now).await;
        assert_eq!(pass.is_ok(), whole, "{name}: {pass:?}");
        if !whole {
            assert_eq!(state.open_items.as_ref(), Some(&open), "{name}");
            assert!(state.pending_results.is_empty(), "{name}");
            assert!(state.last_complete_item_pass_utc.is_none(), "{name}");
        }
    }
    Ok(())
}

/// A provider listing `listed` and answering every 물건상세 with a synthetic photo URL.
async fn detail_provider(listed: &[Value]) -> anyhow::Result<MockServer> {
    let contract = source_contract()?;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(contract.item_list.path.clone()))
        .and(query_param("prptDivCd", "0007"))
        .and(query_param("pvctTrgtYn", "N"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows(listed)))
        .with_priority(1)
        .mount(&server)
        .await;
    // 물건상세 of the open condition, with a synthetic photo URL (no real data).
    Mock::given(method("GET"))
        .and(path(contract.item_detail.path.clone()))
        .and(query_param("cltrMngNo", "A-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows(&[json!({
            "cltrMngNo": "A-1", "pbctCdtnNo": 1,
            "potoUrlList": [{"potoUrl": "https://example.test/synthetic.jpg"}]
        })])))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(no_data()))
        .with_priority(10)
        .mount(&server)
        .await;
    Ok(server)
}

fn listed_item(cltr: &str, condition: i64, modified: &str, bid_end: &str) -> Value {
    let mut row = item(cltr, condition);
    row["mdfcnDt"] = json!(modified);
    row["cltrBidEndDt"] = json!(bid_end);
    row
}

fn complete(photos: u32) -> LineOutcome {
    LineOutcome {
        complete: true,
        photos_complete: true,
        photos,
        originals: 0,
    }
}

#[tokio::test]
async fn an_open_item_is_detailed_until_its_media_landed_and_again_when_the_provider_changes_it(
) -> anyhow::Result<()> {
    let contract = source_contract()?;
    let server =
        detail_provider(&[listed_item("A-1", 1, "20990101090000", "209901101000")]).await?;

    let mut state = State::default();
    let first = at("2099-01-01T00:00:00Z");
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let report = collect(&contract, &mut fetcher, &mut state, first).await?;
    assert_eq!(report.details_received, 1);
    assert_eq!(report.details_owed, 0);
    assert_eq!(report.details_errored, 0);
    assert_eq!(report.fetched.len(), 1);
    assert!(!report.fetched[0].refresh);
    // Received is not complete: nothing is marked until the media step says its media landed.
    assert!(state.items.is_empty());
    let detail_lines = fetcher
        .lines
        .get(&Api::ItemDetail)
        .cloned()
        .unwrap_or_default();
    assert_eq!(detail_lines.len(), 1);
    // The detail line kept the photo URL and never the service key.
    assert!(detail_lines[0].contains("synthetic.jpg"));
    assert!(detail_lines[0].contains("cltrMngNo"));
    assert!(!detail_lines[0].contains(KEY));

    // Its media did not all land (a cap, a timeout): an hour later it is asked again.
    assert_eq!(
        settle_details(&mut state, &report.fetched, &[LineOutcome::default()]),
        0
    );
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let report = collect(
        &contract,
        &mut fetcher,
        &mut state,
        at("2099-01-01T01:00:00Z"),
    )
    .await?;
    assert_eq!(report.details_received, 1);
    assert_eq!(
        settle_details(&mut state, &report.fetched, &[complete(2)]),
        1
    );
    assert_eq!(state.items["A-1"].photos, 2);

    // Three hours later the item list is due again with the same row: detail is not re-asked.
    let later = at("2099-01-01T03:00:00Z");
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let report = collect(&contract, &mut fetcher, &mut state, later).await?;
    assert!(report.item_pass_complete);
    assert_eq!(report.details_received, 0);
    assert!(!fetcher.lines.contains_key(&Api::ItemDetail));

    // A status change is not a change of the detail; the provider's modification stamp is.
    let mut status_only = listed_item("A-1", 1, "20990101090000", "209901101000");
    status_only["pbctStatCd"] = json!("0002");
    let server = detail_provider(&[status_only]).await?;
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let report = collect(
        &contract,
        &mut fetcher,
        &mut state,
        at("2099-01-01T06:00:00Z"),
    )
    .await?;
    assert_eq!(report.details_received, 0);
    let server =
        detail_provider(&[listed_item("A-1", 1, "20990101150000", "209901101000")]).await?;
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let report = collect(
        &contract,
        &mut fetcher,
        &mut state,
        at("2099-01-01T09:00:00Z"),
    )
    .await?;
    assert_eq!(report.details_received, 1);
    assert_eq!(report.details_refreshed, 1);
    assert!(report.fetched[0].refresh);
    Ok(())
}

fn listed(digest: &str, ends: Option<&str>) -> Listed {
    Listed {
        bid_ends_kst: ends.map(str::to_owned),
        digest: digest.to_owned(),
    }
}

fn item_mark(seen: &[&str], photos: u32) -> ItemMark {
    ItemMark {
        seen: seen.iter().map(|digest| (*digest).to_owned()).collect(),
        photos,
        originals: 0,
        media_fields: MEDIA_FIELDS,
    }
}

#[test]
fn an_item_completed_before_the_maps_were_media_is_fetched_once_more_without_a_refresh() {
    let mut state = State::default();
    let open = BTreeSet::from([key("A-1", 1)]);
    state
        .listed
        .insert(key("A-1", 1), listed("d1", Some("20990110100000")));
    state.items.insert(
        "A-1".to_owned(),
        ItemMark {
            media_fields: 0,
            ..item_mark(&["d1"], 3)
        },
    );
    let owed = owed_details(&mut state, &open, at("2099-01-01T00:00:00Z"));
    assert_eq!(owed.len(), 1);
    // Not a refresh: the photos it already stored are not downloaded again.
    assert!(!owed[0].refresh);
    state.items.insert("A-1".to_owned(), item_mark(&["d1"], 3));
    assert!(owed_details(&mut state, &open, at("2099-01-01T00:00:00Z")).is_empty());
}

#[tokio::test]
async fn bid_info_is_asked_once_per_item_and_announcement_details_once_per_announcement(
) -> anyhow::Result<()> {
    let contract = source_contract()?;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(contract.item_list.path.clone()))
        .and(query_param("prptDivCd", "0007"))
        .and(query_param("pvctTrgtYn", "N"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows(&[
            listed_item("A-1", 1, "20990101090000", "209901101000"),
            listed_item("A-1", 2, "20990101090000", "209901201000"),
        ])))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(contract.announcement_list.path.clone()))
        .and(query_param("prptDivCd", "0007"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows(&[
            json!({"pbancMngNo": "209901-00001-00", "onbidPbancNo": 1, "pbctNo": 1}),
        ])))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(no_data()))
        .with_priority(10)
        .mount(&server)
        .await;

    let mut state = State::default();
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let report = collect(
        &contract,
        &mut fetcher,
        &mut state,
        at("2099-01-01T00:00:00Z"),
    )
    .await?;
    // One item with two rounds: one bid-info call, through its earliest-closing round.
    assert_eq!(report.bid_infos_received, 1);
    assert!(state.bid_infos.contains_key("A-1"));
    let asked = fetcher
        .lines
        .get(&Api::ItemBidInfo)
        .cloned()
        .unwrap_or_default();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].contains("\"pbctCdtnNo\":\"1\""));
    // The listed announcement is asked once; it is complete only after its attachments settle.
    assert_eq!(report.announcements_received, 1);
    assert!(state.announcements.is_empty());
    assert_eq!(
        super::settle_announcements(&mut state, &report.announcements_fetched, &[complete(0)]),
        1
    );

    // An hour later nothing changed: neither is asked again.
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let report = collect(
        &contract,
        &mut fetcher,
        &mut state,
        at("2099-01-01T01:00:00Z"),
    )
    .await?;
    assert_eq!(report.bid_infos_received, 0);
    assert_eq!(report.announcements_received, 0);
    assert!(!fetcher.lines.contains_key(&Api::ItemBidInfo));
    assert!(!fetcher.lines.contains_key(&Api::AnnouncementDetail));
    Ok(())
}

fn owed_keys(
    state: &mut State,
    open: &BTreeSet<ItemKey>,
    now: DateTime<Utc>,
) -> Vec<(ItemKey, bool)> {
    owed_details(state, open, now)
        .into_iter()
        .map(|owed| (owed.key, owed.refresh))
        .collect()
}

#[test]
fn one_detail_serves_every_round_of_an_item_until_a_round_shows_a_new_stamp() {
    // 2099-01-05 00:00 UTC = 09:00 KST. A has three rounds (one ended), B one.
    let now = at("2099-01-05T00:00:00Z");
    let mut state = State::default();
    let mut open = BTreeSet::from([key("A", 1), key("A", 2), key("A", 3), key("B", 1)]);
    state
        .listed
        .insert(key("A", 1), listed("m1", Some("20990301100000")));
    state
        .listed
        .insert(key("A", 2), listed("m1", Some("20990201100000")));
    state
        .listed
        .insert(key("A", 3), listed("m1", Some("20990104100000")));
    state
        .listed
        .insert(key("B", 1), listed("m1", Some("20990401100000")));

    // One detail per item, asked through its earliest-closing round whose bid has not ended.
    assert_eq!(
        owed_keys(&mut state, &open, now),
        [(key("A", 2), false), (key("B", 1), false)]
    );
    let owed = owed_details(&mut state, &open, now);
    let fetched = owed
        .iter()
        .enumerate()
        .map(|(line, owed)| super::Fetched {
            key: owed.key.clone(),
            seen: owed.seen.clone(),
            refresh: owed.refresh,
            line,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        settle_details(&mut state, &fetched, &[complete(3), LineOutcome::default()]),
        1
    );
    // A is complete for all three rounds; B's media did not land, so B alone is owed.
    assert_eq!(owed_keys(&mut state, &open, now), [(key("B", 1), false)]);
    assert_eq!(
        Coverage::of(
            &State {
                open_items: Some(open.clone()),
                ..state.clone()
            },
            now
        )
        .covered,
        2,
        "A's two rounds whose bid has not ended"
    );

    // A new round with a stamp A was complete at is not a reason to ask again.
    open.insert(key("A", 4));
    state
        .listed
        .insert(key("A", 4), listed("m1", Some("20990501100000")));
    assert_eq!(owed_keys(&mut state, &open, now), [(key("B", 1), false)]);
    // A new round with a new stamp is, and so is an existing round whose stamp changed.
    for (round, digest) in [(5, "m1"), (1, "m2")] {
        let mut changed = state.clone();
        let mut open = open.clone();
        open.insert(key("A", round));
        changed
            .listed
            .insert(key("A", round), listed(digest, Some("20990601100000")));
        let expect_a = digest != "m1";
        let owed = owed_keys(&mut changed, &open, now);
        assert_eq!(
            owed.iter()
                .any(|(owed, refresh)| owed.cltr_mng_no == "A" && *refresh),
            expect_a,
            "round {round} at {digest}"
        );
    }
    // A round that closes (leaves the list) asks nothing.
    open.remove(&key("A", 1));
    assert_eq!(owed_keys(&mut state, &open, now), [(key("B", 1), false)]);
}

#[test]
fn the_per_round_marks_of_adr_0330_fold_into_their_items() -> anyhow::Result<()> {
    let old: State = serde_json::from_value(json!({
        "details": [[{"cltr_mng_no": "A", "pbct_cdtn_no": 1}, {"digest": "m1", "photos": 2}]]
    }))?;
    let mut state = old;
    let open = BTreeSet::from([key("A", 1), key("A", 2)]);
    state.listed.insert(key("A", 1), listed("m1", None));
    state.listed.insert(key("A", 2), listed("m1", None));
    // Folded at the media fields of its time (none of the added maps): asked once more, and
    // not as a refresh, so the photos it stored are not downloaded again.
    let owed = owed_details(&mut state, &open, at("2099-01-01T00:00:00Z"));
    assert_eq!(owed.len(), 1);
    assert!(!owed[0].refresh);
    assert!(state.details.is_empty());
    assert_eq!(
        state.items["A"],
        ItemMark {
            media_fields: 0,
            ..item_mark(&["m1"], 2)
        }
    );
    // The folded state no longer writes the per-round field.
    assert!(!serde_json::to_string(&state)?.contains("\"details\""));
    Ok(())
}

#[test]
fn details_are_owed_open_before_ended_new_before_changed_earliest_end_first() {
    // 2099-01-05 00:00 UTC = 09:00 KST.
    let now = at("2099-01-05T00:00:00Z");
    let mut state = State::default();
    let open = BTreeSet::from([
        key("ENDED", 1),
        key("LATE", 1),
        key("SOON", 1),
        key("NO-END", 1),
        key("CHANGED", 1),
        key("SAME", 1),
    ]);
    state
        .listed
        .insert(key("ENDED", 1), listed("d", Some("20990104120000")));
    state
        .listed
        .insert(key("LATE", 1), listed("d", Some("20990301100000")));
    state
        .listed
        .insert(key("SOON", 1), listed("d", Some("20990105100000")));
    state.listed.insert(key("NO-END", 1), listed("d", None));
    state
        .listed
        .insert(key("CHANGED", 1), listed("new", Some("20990105100000")));
    state
        .listed
        .insert(key("SAME", 1), listed("d", Some("20990105100000")));
    state
        .items
        .insert("CHANGED".to_owned(), item_mark(&["old"], 1));
    state.items.insert("SAME".to_owned(), item_mark(&["d"], 1));

    let owed = owed_details(&mut state, &open, now);
    let order = owed
        .iter()
        .map(|owed| owed.key.cltr_mng_no.as_str())
        .collect::<Vec<_>>();
    assert_eq!(order, ["SOON", "LATE", "NO-END", "CHANGED", "ENDED"]);
    assert!(owed
        .iter()
        .all(|owed| owed.refresh == (owed.key.cltr_mng_no == "CHANGED")));
}

#[test]
fn an_item_owed_only_appraisals_waits_behind_every_item_still_owed_photos() {
    // 2099-01-05 00:00 UTC = 09:00 KST. SOON closes first, LATE last.
    let now = at("2099-01-05T00:00:00Z");
    let mut state = State::default();
    let open = BTreeSet::from([key("SOON", 1), key("LATE", 1)]);
    state
        .listed
        .insert(key("SOON", 1), listed("d", Some("20990105100000")));
    state
        .listed
        .insert(key("LATE", 1), listed("d", Some("20990301100000")));
    let fetched = owed_details(&mut state, &open, now)
        .into_iter()
        .enumerate()
        .map(|(line, owed)| super::Fetched {
            key: owed.key,
            seen: owed.seen,
            refresh: owed.refresh,
            line,
        })
        .collect::<Vec<_>>();
    // SOON's photos landed, its appraisal did not; LATE got nothing.
    let photos_only = LineOutcome {
        complete: false,
        photos_complete: true,
        photos: 3,
        originals: 0,
    };
    assert_eq!(
        settle_details(&mut state, &fetched, &[photos_only, LineOutcome::default()]),
        0
    );
    let order = |state: &mut State, open: &BTreeSet<ItemKey>| {
        owed_details(state, open, now)
            .into_iter()
            .map(|owed| owed.key.cltr_mng_no)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&mut state, &open), ["LATE", "SOON"]);
    // A new stamp on SOON may bring new photos: it is owed photos again.
    let mut changed = state.clone();
    changed
        .listed
        .insert(key("SOON", 1), listed("d2", Some("20990105100000")));
    assert_eq!(order(&mut changed, &open), ["SOON", "LATE"]);
    // Its appraisal lands later: complete, and no longer remembered as photos-only.
    assert_eq!(settle_details(&mut state, &fetched[..1], &[complete(3)]), 1);
    assert!(state.photos_landed.is_empty());
    assert_eq!(order(&mut state, &open), ["LATE"]);
}

#[test]
fn a_mark_made_before_the_list_was_read_adopts_its_digest_instead_of_a_refetch() {
    let mut state = State::default();
    state.items.insert("A".to_owned(), item_mark(&[], 0));
    let open = BTreeSet::from([key("A", 1)]);
    assert!(owed_details(&mut state, &open, at("2099-01-01T00:00:00Z")).is_empty());
    state.listed.insert(key("A", 1), listed("d", None));
    assert!(owed_details(&mut state, &open, at("2099-01-01T00:00:00Z")).is_empty());
    assert_eq!(state.items["A"].seen, BTreeSet::from(["d".to_owned()]));
}

#[test]
fn the_list_digest_reads_only_the_refresh_fields_and_the_bid_end_is_korean_time(
) -> anyhow::Result<()> {
    let contract = source_contract()?;
    let a = listed_of(
        &contract.item_detail,
        &listed_item("A", 1, "20990101090000", "209901101000"),
    );
    let mut status = listed_item("A", 1, "20990101090000", "209901101000");
    status["pbctStatCd"] = json!("0010");
    assert_eq!(listed_of(&contract.item_detail, &status), a);
    let modified = listed_of(
        &contract.item_detail,
        &listed_item("A", 1, "20990102090000", "209901101000"),
    );
    assert_ne!(modified.digest, a.digest);
    assert_eq!(a.bid_ends_kst.as_deref(), Some("20990110100000"));
    assert_eq!(
        kst14(&json!("20990110100030")).as_deref(),
        Some("20990110100030")
    );
    assert_eq!(kst14(&json!("2099-01-10")), None);
    assert_eq!(kst14_of(at("2099-01-10T01:00:00Z")), "20990110100000");
    Ok(())
}

#[test]
fn coverage_counts_the_conditions_whose_bid_has_not_ended() {
    let now = at("2099-01-05T00:00:00Z");
    let mut state = State {
        open_items: Some(BTreeSet::from([
            key("A", 1),
            key("B", 1),
            key("C", 1),
            key("D", 1),
            key("E", 1),
        ])),
        ..State::default()
    };
    state
        .listed
        .insert(key("D", 1), listed("d", Some("20990101000000")));
    state.items.insert("A".to_owned(), item_mark(&["d"], 3));
    state.items.insert("B".to_owned(), item_mark(&["d"], 0));
    state.items.insert("D".to_owned(), item_mark(&["d"], 3));
    // E's photos have their originals; A shows only thumbnails.
    state.items.insert(
        "E".to_owned(),
        ItemMark {
            originals: 2,
            ..item_mark(&["d"], 3)
        },
    );
    let coverage = Coverage::of(&state, now);
    assert_eq!(
        (
            coverage.open,
            coverage.covered,
            coverage.with_photos,
            coverage.with_originals
        ),
        (4, 3, 2, 1)
    );
    let text = coverage.prometheus(now);
    assert!(text.contains("foundation_onbid_item_detail_with_originals_conditions 1\n"));
    assert!(text.contains("foundation_onbid_item_detail_coverage_ratio 0.75\n"));
    assert!(text.contains("foundation_onbid_item_detail_open_conditions 4\n"));
    assert!(text.contains("foundation_onbid_photo_original_rule_mismatched 0\n"));
    assert!(Coverage::default()
        .prometheus(now)
        .contains("coverage_ratio 1\n"));
}

#[test]
fn the_media_memo_keeps_the_open_items_only_and_the_state_round_trips() -> anyhow::Result<()> {
    let mut state = State {
        open_items: Some(BTreeSet::from([key("A", 1)])),
        ..State::default()
    };
    let known = |cltr: &str| MediaRef {
        sha256: "a".repeat(64),
        media_format: "jpg".to_owned(),
        size_bytes: 1,
        cltr_mng_no: cltr.to_owned(),
        source: None,
    };
    state
        .media
        .insert("https://www.onbid.co.kr/a.jpg".to_owned(), known("A"));
    state
        .media
        .insert("https://www.onbid.co.kr/b.jpg".to_owned(), known("GONE"));
    state.items.insert("A".to_owned(), item_mark(&["d"], 1));
    state
        .listed
        .insert(key("A", 1), listed("d", Some("20990101000000")));
    prune_media_memo(&mut state);
    assert_eq!(state.media.len(), 1);

    let text = serde_json::to_string(&state)?;
    let back: State = serde_json::from_str(&text)?;
    assert_eq!(back, state);
    // A state from before per-round marks (`detailed`, no details) loads with nothing complete.
    let old: State =
        serde_json::from_value(json!({"detailed": [{"cltr_mng_no": "A", "pbct_cdtn_no": 1}]}))?;
    assert!(old.details.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_spent_budget_stops_the_api_and_leaves_the_pass_incomplete() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let now = at("2099-01-01T00:00:00Z");
    let mut state = State::default();
    state.roll_budget(now);
    state.budget.quota_answered.insert("item_list".to_owned());
    let server = provider(&[item("A-1", 1)]).await?;
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let report = collect(&contract, &mut fetcher, &mut state, now).await?;
    assert!(report.item_pass_attempted && !report.item_pass_complete);
    assert!(report.stopped_by_budget.contains(&"item_list".to_owned()));
    assert!(state.open_items.is_none() && state.last_complete_item_pass_utc.is_none());
    assert!(!fetcher.lines.contains_key(&Api::ItemList));
    Ok(())
}

#[tokio::test]
async fn a_per_second_answer_slows_the_api_and_the_request_is_asked_again() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let now = at("2099-01-01T00:00:00Z");
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"header": {"resultCode": "23", "resultMsg": "LIMITED_NUMBER_OF_SERVICE_REQUESTS_PER_SECOND_EXCEEDS_ERROR"}})))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("X-RateLimit-Limit", "100000")
                .insert_header("X-RateLimit-Remaining", "99998")
                .set_body_json(rows(&[item("A-1", 1)])),
        )
        .with_priority(2)
        .mount(&server)
        .await;
    let mut state = State::default();
    state.roll_budget(now);
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let params = [
        ("cltrMngNo", "A-1".to_owned()),
        ("pbctCdtnNo", "1".to_owned()),
    ];
    let sent = fetcher
        .send(&mut state, Api::ItemDetail, &params, now)
        .await?;
    assert!(matches!(sent, super::Sent::Answer(Answer::Rows { .. })));
    assert_eq!(state.budget.calls.get("item_detail").copied(), Some(2));
    assert!(!state.budget.quota_answered.contains("item_detail"));
    // Only the answer that was data is a Bronze line; the slow-down is in the run's evidence.
    assert_eq!(fetcher.lines.get(&Api::ItemDetail).map(Vec::len), Some(1));
    let evidence = fetcher.rate_evidence();
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].throttles, 1);
    assert_eq!(
        evidence[0].slow_downs_by_reason.get("provider_code_23"),
        Some(&1)
    );
    assert_eq!(
        evidence[0].quota.and_then(|quota| quota.limit),
        Some(100_000)
    );
    Ok(())
}

#[tokio::test]
async fn remaining_zero_in_the_rate_limit_fields_does_not_stop_the_api_for_the_day(
) -> anyhow::Result<()> {
    // 2026-12-02: data.go.kr sends X-RateLimit-* without a window; `limit 35, remaining 0` was a
    // window of seconds (RTMS run 7dc66e5d). Only the provider's quota answer stops the day.
    let contract = source_contract()?;
    let now = at("2099-01-01T00:00:00Z");
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("X-RateLimit-Limit", "35")
                .insert_header("X-RateLimit-Remaining", "0")
                .set_body_json(rows(&[item("A-1", 1)])),
        )
        .mount(&server)
        .await;
    let mut state = State::default();
    state.roll_budget(now);
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let params = [
        ("cltrMngNo", "A-1".to_owned()),
        ("pbctCdtnNo", "1".to_owned()),
    ];
    let first = fetcher
        .send(&mut state, Api::ItemDetail, &params, now)
        .await?;
    assert!(matches!(first, super::Sent::Answer(Answer::Rows { .. })));
    let second = fetcher
        .send(&mut state, Api::ItemDetail, &params, now)
        .await?;
    assert!(matches!(second, super::Sent::Answer(Answer::Rows { .. })));
    assert_eq!(state.budget.calls.get("item_detail").copied(), Some(2));
    assert!(state.budget.quota_answered.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_429_that_outlasts_the_old_backoff_is_still_waited_out_and_answered() -> anyhow::Result<()>
{
    // 2026-12-04: the key's per-second limit (code 23) is shared with the old gongzzang production's daily
    // batch (17:00-17:50Z); a 429 is waited out as long as it lasts, never parks the API for the run or the
    // day. One 429 more than the old 63 s backoff let through.
    let contract = source_contract()?;
    let now = at("2099-01-01T00:00:00Z");
    let server = MockServer::start().await;
    let refused = super::DATA_GO_KR.max_attempts * 7 + 1;
    Mock::given(method("GET"))
        .and(path(contract.item_detail.path.clone()))
        .respond_with(ResponseTemplate::new(429).set_body_json(json!({"OpenAPI_ServiceResponse": {
            "cmmMsgHeader": {"errMsg": "LIMITED_NUMBER_OF_SERVICE_REQUESTS_PER_SECOND_EXCEEDS_ERROR",
                             "returnReasonCode": "23"}}})))
        .up_to_n_times(u64::from(refused))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows(&[item("A-1", 1)])))
        .with_priority(10)
        .mount(&server)
        .await;
    let mut state = State::default();
    state.roll_budget(now);
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let params = [
        ("cltrMngNo", "A-1".to_owned()),
        ("pbctCdtnNo", "1".to_owned()),
    ];
    let answered = fetcher
        .send(&mut state, Api::ItemDetail, &params, now)
        .await?;
    assert!(matches!(answered, super::Sent::Answer(Answer::Rows { .. })));
    assert!(
        state.budget.quota_answered.is_empty(),
        "no day's park on a 429"
    );
    assert_eq!(
        state.budget.calls.get("item_detail").copied(),
        Some(refused + 1),
        "every 429 and the answer, each counted"
    );
    assert!(
        fetcher.lines.contains_key(&Api::ItemDetail),
        "the answer is a Bronze line"
    );
    Ok(())
}

#[tokio::test]
async fn a_429_window_is_waited_out_and_holds_only_its_own_api() -> anyhow::Result<()> {
    // A 429 window shorter than the waits is outlasted. The gateway limits
    // each API on its own (addendum 2026-12-05 g; Onbid 2026-12-04: one key rate held every API at
    // item_bid_result's 10 a second after its one throttle), so the throttled API's rate holds it alone.
    let contract = source_contract()?;
    let now = at("2099-01-01T00:00:00Z");
    let server = MockServer::start().await;
    let window = super::DATA_GO_KR.max_attempts + 2;
    Mock::given(method("GET"))
        .and(path(contract.item_detail.path.clone()))
        .respond_with(ResponseTemplate::new(429).set_body_string("TooManyRequests"))
        .up_to_n_times(u64::from(window))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows(&[item("A-1", 1)])))
        .with_priority(10)
        .mount(&server)
        .await;
    let mut state = State::default();
    state.roll_budget(now);
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    let params = [
        ("cltrMngNo", "A-1".to_owned()),
        ("pbctCdtnNo", "1".to_owned()),
    ];
    let sent = fetcher
        .send(&mut state, Api::ItemDetail, &params, now)
        .await?;
    assert!(matches!(sent, super::Sent::Answer(Answer::Rows { .. })));
    assert!(
        state.budget.quota_answered.is_empty(),
        "a window, not the day"
    );
    assert_eq!(
        state.budget.calls.get("item_detail").copied(),
        Some(window + 1)
    );
    let other = fetcher.send(&mut state, Api::ItemList, &[], now).await?;
    assert!(matches!(other, super::Sent::Answer(Answer::Rows { .. })));
    // One rate per API: the window's throttles are item_detail's, and item_list is not held by them.
    let evidence = fetcher.rate_evidence();
    assert_eq!(evidence.len(), 2);
    assert_eq!(
        (evidence[0].api.as_str(), evidence[1].api.as_str()),
        ("item_detail", "item_list")
    );
    assert_eq!(evidence[0].requests, u64::from(window + 1));
    assert_eq!(evidence[0].throttles, u64::from(window));
    assert!(evidence[0].limited_to_per_second.is_some());
    assert_eq!(evidence[1].requests, 1);
    assert_eq!(evidence[1].throttles, 0);
    assert_eq!(evidence[1].limited_to_per_second, None);
    let paces = fetcher.rates.learned();
    assert!(paces.contains_key("item_detail") && !paces.contains_key("item_list"));
    Ok(())
}

#[test]
fn a_parked_api_waits_for_the_next_kst_midnight_and_only_a_run_of_parked_apis_alone_fails() {
    let parked = std::collections::BTreeSet::from(["item_detail".to_owned()]);
    // 02:04Z is 11:04 KST: the quotas reset at the next KST midnight, 15:00Z.
    let now = at("2026-12-03T02:04:00Z");
    assert_eq!(super::quota_reset(now), at("2026-12-03T15:00:00Z"));
    assert_eq!(
        super::quota_reset(at("2026-12-03T15:00:00Z")),
        at("2026-12-04T15:00:00Z")
    );
    assert_eq!(
        super::parked_until(&parked, now),
        std::collections::BTreeMap::from([(
            "item_detail".to_owned(),
            "2026-12-03T15:00:00+00:00".to_owned()
        )])
    );
    assert_eq!(
        super::run_warning(&parked, now, &[]).as_deref(),
        Some("provider quota spent, parked until 2026-12-03T15:00:00+00:00: item_detail")
    );
    assert_eq!(
        super::run_warning(&std::collections::BTreeSet::new(), now, &[]),
        None
    );
    assert!(super::all_parked(["item_detail"], &parked, false));
    assert!(
        !super::all_parked(["item_detail"], &parked, true),
        "it landed something"
    );
    assert!(!super::all_parked(
        ["item_detail", "item_list"],
        &parked,
        false
    ));
    assert!(
        !super::all_parked(std::iter::empty::<&str>(), &parked, false),
        "nothing planned"
    );
}

#[test]
fn a_state_saved_with_the_old_day_parks_loads_without_them() {
    // 2026-12-03: `quota_refused` held 429s under the day's rule, none from a quota answer; the field is now
    // `quota_answered`, so the old parks are not read.
    let state: State = serde_json::from_value(json!({"budget": {
        "kst_date": "2026-12-04", "calls": {"item_detail": 99}, "quota_refused": ["item_detail"]}}))
    .unwrap();
    assert!(state.budget.quota_answered.is_empty());
    assert_eq!(state.budget.calls.get("item_detail").copied(), Some(99));
}

#[tokio::test]
async fn the_gateway_quota_answer_waits_for_tomorrow_and_a_refusal_fails_the_run(
) -> anyhow::Result<()> {
    let contract = source_contract()?;
    let now = at("2099-01-01T00:00:00Z");
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(contract.announcement_list.path.clone()))
        .respond_with(ResponseTemplate::new(429).set_body_string("API token quota exceeded"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(no_data()))
        .with_priority(10)
        .mount(&server)
        .await;
    let mut state = State::default();
    let mut fetcher = Fetcher::new(&contract, &server.uri(), KEY)?;
    collect(&contract, &mut fetcher, &mut state, now).await?;
    assert!(state.budget.quota_answered.contains("announcement_list"));
    assert_eq!(
        state.budget.calls.get("announcement_list").copied(),
        Some(1)
    );

    let refusing = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": {"resultCode": "30", "resultMsg": "SERVICE_KEY_IS_NOT_REGISTERED_ERROR"}})))
        .mount(&refusing)
        .await;
    let mut fetcher = Fetcher::new(&contract, &refusing.uri(), KEY)?;
    let error = collect(&contract, &mut fetcher, &mut State::default(), now)
        .await
        .err()
        .map(|error| format!("{error:#}"))
        .unwrap_or_default();
    assert!(
        error.contains("SERVICE_KEY_IS_NOT_REGISTERED_ERROR"),
        "{error}"
    );
    assert!(!error.contains(KEY));
    Ok(())
}

#[tokio::test]
async fn one_api_of_one_run_is_one_gzip_object_of_its_lines() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let now = at("2099-01-02T03:04:05Z");
    let root = tempfile::tempdir()?;
    let lines = vec![
        r#"{"operation":"getRlstCltrList2","body":"{}"}"#.to_owned(),
        "{}".to_owned(),
    ];
    let object = persist::<PgBronzeIngestUnitOfWork, dyn ObjectStorageService>(
        &contract,
        root.path(),
        Api::ItemList,
        &lines,
        now,
        None,
    )
    .await?;
    assert!(!object.written);
    assert_eq!(
        object.object_key,
        format!(
            "bronze/source=datagokr__onbid_real_estate_item/item-list--sha256-{}.gz",
            object.checksum_sha256
        ),
        "the key names the bytes, not the run"
    );
    assert_eq!(object.lines, 2);
    let mut text = String::new();
    flate2::read::GzDecoder::new(
        std::fs::read(root.path().join(object.local_path.unwrap_or_default()))?.as_slice(),
    )
    .read_to_string(&mut text)?;
    assert_eq!(text, format!("{}\n{}\n", lines[0], lines[1]));
    assert!(PREFIX.starts_with("FOUNDATION_PLATFORM_"));
    Ok(())
}

// Incident 2026-11-11: 2,569 items left the list before the detail backlog reached
// them, and the collector forgot them with the list, so they never got a 물건상세 or photos.
#[test]
fn an_item_that_leaves_the_list_without_its_detail_is_owed_one_as_a_closed_item() {
    let first = at("2099-01-01T00:00:00Z");
    let mut state = State::default();
    let opened = BTreeSet::from([key("A-1", 1), key("B-1", 1), key("C-1", 1), key("C-1", 2)]);
    close_vanished(&mut state, opened, first);
    // B-1 was detailed while open; C-1 is still listed through another round.
    state.items.insert("B-1".to_owned(), ItemMark::default());
    close_vanished(
        &mut state,
        BTreeSet::from([key("C-1", 2)]),
        at("2099-01-01T03:00:00Z"),
    );
    assert_eq!(
        state.closed_owed.keys().cloned().collect::<Vec<_>>(),
        vec![key("A-1", 1)]
    );
}

#[test]
fn a_closed_item_is_let_go_once_its_media_landed_or_after_its_asks() {
    use super::closed::{settle_closed, CLOSED_MAX_ASKS};

    let mut state = State::default();
    state.closed_owed.insert(key("A-1", 1), 0);
    state.closed_owed.insert(key("B-1", 1), CLOSED_MAX_ASKS - 1);
    state.closed_owed.insert(key("C-1", 1), 0);
    let fetched = [key("A-1", 1), key("B-1", 1), key("C-1", 1)]
        .into_iter()
        .enumerate()
        .map(|(line, key)| super::Fetched {
            key,
            seen: BTreeSet::new(),
            refresh: false,
            line,
        })
        .collect::<Vec<_>>();
    let complete = LineOutcome {
        complete: true,
        ..LineOutcome::default()
    };
    let mut report = super::closed::ClosedReport {
        fetched,
        ..Default::default()
    };
    settle_closed(
        &mut state,
        &mut report,
        &[complete, LineOutcome::default(), LineOutcome::default()],
    );
    assert_eq!((report.landed, report.owed), (1, 1));
    // B-1 spent its last ask; C-1 is asked again by a later run.
    assert_eq!(
        state.closed_owed.into_iter().collect::<Vec<_>>(),
        vec![(key("C-1", 1), 1)]
    );
}

#[test]
fn a_seed_adds_only_the_closed_items_not_listed_and_not_owed_already() {
    use super::closed::seed_closed;

    let mut state = State {
        open_items: Some(BTreeSet::from([key("A-1", 1)])),
        ..State::default()
    };
    state.closed_owed.insert(key("B-1", 1), 2);
    let added = seed_closed(&mut state, &[key("A-1", 1), key("B-1", 1), key("C-1", 1)]);
    assert_eq!(added, 1);
    assert_eq!(state.closed_owed.get(&key("B-1", 1)), Some(&2));
    assert_eq!(state.closed_owed.get(&key("C-1", 1)), Some(&0));
    // The state round-trips with its closed items.
    let text = serde_json::to_string(&state).unwrap_or_default();
    assert_eq!(serde_json::from_str::<State>(&text).ok(), Some(state));
}

#[test]
fn the_state_file_is_read_and_written_as_one_copy_and_an_earlier_file_still_reads(
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("state.json");
    assert_eq!(State::load(&path)?, State::default(), "no file yet");
    let mut state = State::default();
    state.listed.insert(
        key("C-1", 1),
        Listed {
            bid_ends_kst: Some("20990102030405".to_owned()),
            digest: "d1".to_owned(),
        },
    );
    state.closed_owed.insert(key("C-2", 3), 2);
    state.media.insert(
        "https://media.invalid/a.jpg".to_owned(),
        MediaRef {
            sha256: "0".repeat(64),
            media_format: "jpg".to_owned(),
            size_bytes: 9,
            cltr_mng_no: "C-1".to_owned(),
            source: None,
        },
    );
    state.save(&path)?;
    assert_eq!(State::load(&path)?, state);
    assert!(
        !path.with_extension("json.tmp").exists(),
        "installed by rename"
    );
    // The file an earlier release wrote (a JSON tree: keys in name order, a field no longer read)
    // is the same state.
    let earlier = json!({
        "state": serde_json::to_value(&state)?,
        "schema_version": super::STATE_SCHEMA,
        "written_by": "an earlier release",
    });
    std::fs::write(&path, serde_json::to_vec_pretty(&earlier)?)?;
    assert_eq!(State::load(&path)?, state);
    // Another schema, or a file without a state, refuses.
    std::fs::write(&path, r#"{"schema_version": "other.v9", "state": {}}"#)?;
    assert!(State::load(&path).is_err());
    std::fs::write(
        &path,
        format!(r#"{{"schema_version": "{}"}}"#, super::STATE_SCHEMA),
    )?;
    assert!(State::load(&path).is_err());
    Ok(())
}
