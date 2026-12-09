use chrono::{DateTime, NaiveDate, Utc};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap()
        .with_timezone(&Utc)
}

fn date(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn mark(rows: u64, settled: bool, completed_utc: DateTime<Utc>) -> Mark {
    Mark {
        completed_utc,
        rows,
        settled,
        checksum_sha256: None,
    }
}

/// The contract with only `api`, whose day history starts at `from`.
fn only(api: &str, from: Option<&str>) -> SourceContract {
    let mut contract = source_contract().unwrap();
    contract.apis.retain(|name, _| name == api);
    if let (Some(from), Unit::Day { history_from, .. }) =
        (from, &mut contract.apis.get_mut(api).unwrap().unit)
    {
        *history_from = date(from);
    }
    contract
}

fn page(total: u64, items: &[&str]) -> serde_json::Value {
    json!({"response": {
        "header": {"resultCode": "00", "resultMsg": "NORMAL SERVICE."},
        "body": {
            "numOfRows": items.len(),
            "pageNo": 1,
            "totalCount": total,
            "items": {"item": items.iter().map(|code| json!({"srtnCd": code, "itmsNm": "synthetic"})).collect::<Vec<_>>()},
        },
    }})
}

fn fetcher(server: &MockServer) -> Fetcher {
    Fetcher {
        http: reqwest::Client::new(),
        base_uri: server.uri(),
        service_key: "test".to_owned(),
        rates: ApiRates::default(),
    }
}

#[test]
fn the_contract_reads_and_names_the_two_apis_of_adr_0646() {
    let contract = source_contract().unwrap();
    assert_eq!(
        contract.apis.keys().collect::<Vec<_>>(),
        ["krx_listed_item", "urban_flood_depth_area_statistics"]
    );
    // Root ADR-0629: no bound of our own; the contract states neither spacing nor a daily limit.
    let raw: serde_json::Value = serde_json::from_str(CONTRACT_JSON).unwrap();
    for key in ["request_spacing_ms", "daily_call_limit_per_api"] {
        assert!(raw.get(key).is_none(), "{key} is in the contract");
    }
}

#[test]
fn days_are_owed_newest_first_without_weekends_and_settled_days() {
    let contract = only("krx_listed_item", Some("2026-11-30"));
    // 2026-12-07 (Mon) 14:00 KST: yesterday is Sunday.
    let now = at("2026-12-07T05:00:00Z");
    let mut units = BTreeMap::new();
    let days = |units: &BTreeMap<String, Mark>| {
        owed(&contract, units, now)
            .into_iter()
            .map(|unit| unit.day.unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        days(&units),
        [
            "2026-12-04",
            "2026-12-03",
            "2026-12-02",
            "2026-12-01",
            "2026-11-30"
        ]
    );
    units.insert("krx_listed_item/20261203".to_owned(), mark(2, true, now));
    // A day that answered nothing before it settled is asked again.
    units.insert("krx_listed_item/20261204".to_owned(), mark(0, false, now));
    assert_eq!(
        days(&units),
        ["2026-12-04", "2026-12-02", "2026-12-01", "2026-11-30"]
    );
}

#[test]
fn a_day_without_rows_settles_only_past_its_settle_days() {
    let unit = &only("krx_listed_item", None).apis["krx_listed_item"].unit;
    let asked = date("2026-12-09");
    assert!(
        settled(unit, Some(date("2026-12-08")), 5, asked),
        "rows settle at once"
    );
    assert!(
        !settled(unit, Some(date("2026-12-08")), 0, asked),
        "not yet published"
    );
    assert!(
        settled(unit, Some(date("2026-11-30")), 0, asked),
        "a holiday, or before the history"
    );
}

#[test]
fn a_whole_answer_is_owed_again_after_its_refresh_days() {
    let contract = only("urban_flood_depth_area_statistics", None);
    let now = at("2026-12-09T05:00:00Z");
    let mut units = BTreeMap::new();
    assert_eq!(owed(&contract, &units, now).len(), 1, "never read");
    units.insert(
        "urban_flood_depth_area_statistics".to_owned(),
        mark(24, true, at("2026-11-20T05:00:00Z")),
    );
    assert!(owed(&contract, &units, now).is_empty(), "read 19 days ago");
    units.insert(
        "urban_flood_depth_area_statistics".to_owned(),
        mark(24, true, at("2026-11-01T05:00:00Z")),
    );
    assert_eq!(owed(&contract, &units, now).len(), 1, "read 38 days ago");
}

#[test]
fn a_unit_names_its_day_in_its_key_its_file_id_and_its_parameter() {
    let contract = source_contract().unwrap();
    let day = Owed {
        api: "krx_listed_item".to_owned(),
        day: Some(date("2026-12-04")),
    };
    assert_eq!(day.key(), "krx_listed_item/20261204");
    assert_eq!(day.file_id(), "krx-listed-item-20261204");
    assert_eq!(
        day.params(&contract.apis["krx_listed_item"]),
        [("basDt".to_owned(), "20261204".to_owned())]
    );
    let whole = Owed {
        api: "urban_flood_depth_area_statistics".to_owned(),
        day: None,
    };
    assert_eq!(whole.file_id(), "urban-flood-depth-area-statistics-whole");
    assert!(whole
        .params(&contract.apis["urban_flood_depth_area_statistics"])
        .is_empty());
}

#[tokio::test]
async fn a_unit_is_whole_when_its_pages_hold_the_rows_the_provider_counted() {
    let mut contract = only("krx_listed_item", None);
    contract.apis.get_mut("krx_listed_item").unwrap().page_size = 2;
    let api = contract.apis["krx_listed_item"].clone();
    let server = MockServer::start().await;
    let route = format!("/{}/{}", api.service, api.operation);
    for (number, items) in [("1", vec!["000001", "000002"]), ("2", vec!["000003"])] {
        Mock::given(method("GET"))
            .and(path(route.clone()))
            .and(query_param("basDt", "20261204"))
            .and(query_param("resultType", "json"))
            .and(query_param("pageNo", number))
            .respond_with(ResponseTemplate::new(200).set_body_json(page(3, &items)))
            .mount(&server)
            .await;
    }
    let mut state = State::default();
    let now = at("2026-12-07T05:00:00Z");
    state.roll_budget(now);
    let unit = Owed {
        api: "krx_listed_item".to_owned(),
        day: Some(date("2026-12-04")),
    };
    let answer = ask_unit(&mut fetcher(&server), &contract, &mut state, &unit, now)
        .await
        .unwrap();
    let UnitAnswer::Whole(asked) = answer else {
        panic!("the unit stopped");
    };
    assert_eq!((asked.rows, asked.lines.len(), asked.calls), (3, 2, 2));
    assert!(
        asked.lines.iter().all(|line| !line.contains("serviceKey")),
        "the key is never kept"
    );
}

#[tokio::test]
async fn pages_short_of_the_provider_s_count_fail_the_unit() {
    let mut contract = only("krx_listed_item", None);
    contract.apis.get_mut("krx_listed_item").unwrap().page_size = 2;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("pageNo", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(5, &["000001"])))
        .with_priority(1)
        .mount(&server)
        .await;
    // The next page is empty though the provider counted five.
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(5, &[])))
        .with_priority(10)
        .mount(&server)
        .await;
    let mut state = State::default();
    let now = at("2026-12-07T05:00:00Z");
    let unit = Owed {
        api: "krx_listed_item".to_owned(),
        day: Some(date("2026-12-04")),
    };
    let error = ask_unit(&mut fetcher(&server), &contract, &mut state, &unit, now)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("the provider counted 5"),
        "{error}"
    );
}

#[tokio::test]
async fn the_quota_answer_parks_the_api_for_the_day() {
    let contract = only("urban_flood_depth_area_statistics", None);
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"response": {
            "header": {"resultCode": "22", "resultMsg": "LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR"},
        }})))
        .mount(&server)
        .await;
    let mut state = State::default();
    let now = at("2026-12-09T05:00:00Z");
    state.roll_budget(now);
    let unit = Owed {
        api: "urban_flood_depth_area_statistics".to_owned(),
        day: None,
    };
    let answer = ask_unit(&mut fetcher(&server), &contract, &mut state, &unit, now)
        .await
        .unwrap();
    assert!(matches!(answer, UnitAnswer::Stopped));
    assert!(!state.fits("urban_flood_depth_area_statistics"));
    assert!(!parked_until(&state.budget.quota_answered, now).is_empty());
}
