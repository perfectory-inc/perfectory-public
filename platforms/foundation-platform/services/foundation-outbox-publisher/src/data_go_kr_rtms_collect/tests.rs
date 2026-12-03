use chrono::{DateTime, Utc};
use foundation_publisher_collection::rt_molit_real_transaction_collect::{month_index, Stage};
use foundation_publisher_silver::legal_dong_code_snapshot_stage::CodeRow;

use outbound_http_infrastructure::unreachable_warning;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap()
        .with_timezone(&Utc)
}

fn code(region_cd: &str, status: &str) -> CodeRow {
    CodeRow {
        region_cd: region_cd.to_owned(),
        full_name: "synthetic".to_owned(),
        status: status.to_owned(),
        parent_cd: String::new(),
        rank: String::new(),
        created_date: String::new(),
        abolished_date: String::new(),
        last_work_date: String::new(),
        lowest_name: String::new(),
        jumin_cd: String::new(),
        jijuk_cd: String::new(),
    }
}

#[test]
fn the_contract_reads_and_has_the_twelve_kinds_of_the_export() {
    let contract = source_contract().unwrap();
    assert_eq!(contract.kinds.len(), 12);
    let export =
        foundation_publisher_collection::rt_molit_real_transaction_collect::source_contract()
            .unwrap();
    assert_eq!(
        contract.kinds.keys().collect::<Vec<_>>(),
        export.datasets.keys().collect::<Vec<_>>(),
        "the same kinds as the export it replaces"
    );
    for (name, kind) in &contract.kinds {
        assert_eq!(
            kind.first_month, export.datasets[name].first_month,
            "{name}"
        );
    }
}

#[test]
fn the_history_is_one_contract_value() {
    let mut contract = source_contract().unwrap();
    contract.history_from_month = "2024-11".to_owned();
    assert_eq!(
        contract.first_months().unwrap()["real_transaction_land_trade"],
        "202411"
    );
    // The whole history: the kinds' own first months.
    contract.history_from_month = "2000-01".to_owned();
    assert_eq!(
        contract.first_months().unwrap()["real_transaction_apartment_rent"],
        "201101"
    );
}

#[test]
fn districts_are_the_active_sigungu_and_a_si_with_gu_is_asked_by_its_gu() {
    let rows = [
        code("1100000000", EXISTS), // 시도: not a 시군구
        code("1168000000", EXISTS), // 강남구
        code("1168010100", EXISTS), // a 동: not a 시군구
        code("4111000000", EXISTS), // 수원시, has 구
        code("4111100000", EXISTS), // 장안구
        code("4111300000", EXISTS), // 권선구
        code("4115000000", EXISTS), // 의정부시, no 구
        code("4672000000", "폐지"), // abolished
        code("3611000000", EXISTS), // 세종
    ];
    assert_eq!(
        districts(&rows),
        ["11680", "36110", "41111", "41113", "41150"]
    );
}

#[test]
fn a_month_starts_unless_the_provider_gave_the_day_s_quota_answer() {
    let contract = source_contract().unwrap();
    // Root ADR-0629: no bound of our own; the contract states neither spacing nor a daily limit.
    let raw: serde_json::Value = serde_json::from_str(CONTRACT_JSON).unwrap();
    for key in ["request_spacing_ms", "daily_call_limit_per_api"] {
        assert!(raw.get(key).is_none(), "{key} is back in the contract");
    }
    assert!(!contract.kinds.is_empty());
    let mut state = State::default();
    state.roll_budget(at("2026-11-30T15:40:00Z"));
    let kind = "real_transaction_land_trade";
    assert!(state.fits(kind), "before the API's first answer");
    state.budget.quota_answered.insert(kind.to_owned());
    assert!(
        !state.fits(kind),
        "the provider's quota answer stops the day"
    );
    // A new KST day starts the counts again.
    state.roll_budget(at("2026-12-01T15:40:00Z"));
    assert!(state.fits(kind));
}

#[test]
fn the_months_owed_are_the_export_s_plan_from_the_history_value() {
    let contract = source_contract().unwrap();
    let first_months = contract.first_months().unwrap();
    let work = plan_months(
        &contract.plan,
        first_months
            .iter()
            .map(|(name, first)| (name.as_str(), first.as_str())),
        &State::default().months,
        at("2026-11-30T15:40:00Z"),
    )
    .unwrap();
    // 15:40Z on 11-30 is 00:40 KST on 12-01: the month the provider counts is December.
    let first = &work[0];
    assert_eq!(
        (first.stage, first.month),
        (Stage::Recent, month_index("2026-12").unwrap())
    );
    // The whole history (owner 2026-11-28, D1 ii): each kind from its own first month.
    let earliest = work.iter().map(|item| item.month).min().unwrap();
    assert_eq!(earliest, month_index("2006-01").unwrap());
    assert!(work
        .iter()
        .filter(|item| item.dataset == "real_transaction_apartment_rent")
        .all(|item| item.month >= month_index("2011-01").unwrap()));
}

#[test]
fn a_month_s_object_is_named_by_its_kind_and_month() {
    assert_eq!(
        file_id(
            "real_transaction_land_trade",
            month_index("2026-10").unwrap()
        ),
        "real-transaction-land-trade-202610"
    );
}

#[tokio::test]
async fn an_unreachable_api_stops_its_month_asks_nothing_and_is_asked_again_next_run() {
    let contract = source_contract().unwrap();
    let kind = "real_transaction_land_trade";
    let rate = ProviderRate::new(kind);
    for _ in 0..outbound_http_infrastructure::LOSSES_BEFORE_UNREACHABLE {
        rate.throttled(outbound_http_infrastructure::SlowDown::ConnectionLost, None);
    }
    let mut fetcher = Fetcher {
        http: reqwest::Client::new(),
        base_uri: "http://127.0.0.1:9".to_owned(),
        service_key: "test".to_owned(),
        rate,
        yield_to: None,
        yielded: false,
    };
    let mut state = State::default();

    let answer = ask_month(
        &mut fetcher,
        &contract,
        &mut state,
        kind,
        month_index("2026-10").unwrap(),
        &["00000".to_owned()],
        at("2026-12-02T00:00:00Z"),
    )
    .await
    .unwrap();

    assert!(matches!(answer, MonthAnswer::Stopped));
    assert_eq!(fetcher.rate.requests(), 0, "nothing was sent");
    assert!(
        state.budget.quota_answered.is_empty(),
        "not the day's quota: the next run asks it again"
    );
    assert_eq!(
        unreachable_warning(&fetcher.rate_evidence()).as_deref(),
        Some("unreachable this run, asked again next run: real_transaction_land_trade")
    );
}

#[tokio::test]
async fn a_429_is_waited_out_past_the_old_backoff_and_the_kind_s_month_lands() {
    // 2026-12-03 run f3b55462 failed whole on getRTMSDataSvcInduTrade answering HTTP 429 `TooManyRequests`;
    // 2026-12-04: the key's per-second limit is shared with the old gongzzang production's daily batch. A 429
    // is waited out as long as it lasts and parks nothing (root ADR-0629, addendum 2026-12-04 e).
    let contract = source_contract().unwrap();
    let kind = "real_transaction_industrial_trade";
    let server = MockServer::start().await;
    let refused = outbound_http_infrastructure::DATA_GO_KR.max_attempts * 7 + 1;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{}/{}",
            contract.kinds[kind].service, contract.kinds[kind].operation
        )))
        .respond_with(ResponseTemplate::new(429).set_body_string("TooManyRequests"))
        .up_to_n_times(u64::from(refused))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"response": {"header": {"resultCode": "03", "resultMsg": "NO_DATA"}}}),
        ))
        .with_priority(10)
        .mount(&server)
        .await;
    let mut fetcher = Fetcher {
        http: reqwest::Client::new(),
        base_uri: server.uri(),
        service_key: "test".to_owned(),
        rate: ProviderRate::new(KEY_RATE),
        yield_to: None,
        yielded: false,
    };
    let mut state = State::default();
    let now = at("2026-12-04T17:10:00Z");
    state.roll_budget(now);

    let answer = ask_month(
        &mut fetcher,
        &contract,
        &mut state,
        kind,
        month_index("2026-10").unwrap(),
        &["00000".to_owned()],
        now,
    )
    .await
    .unwrap();
    assert!(matches!(answer, MonthAnswer::Whole(_)));
    assert!(state.fits(kind), "no day's park on a 429");
    assert_eq!(state.budget.calls.get(kind).copied(), Some(refused + 1));
    assert!(parked_until(&state.budget.quota_answered, now).is_empty());
    assert_eq!(
        run_warning(
            &state.budget.quota_answered,
            false,
            now,
            &fetcher.rate_evidence()
        ),
        None
    );
}

#[tokio::test]
async fn a_429_wait_yields_the_key_and_the_month_is_asked_again_after() {
    // Root ADR-0630, 2026-12-04 note: the run's op made the yield file (a run of the key's pool is queued).
    let contract = source_contract().unwrap();
    let kind = "real_transaction_industrial_trade";
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).set_body_string("TooManyRequests"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let yield_to = dir.path().join("yield");
    std::fs::write(&yield_to, b"").unwrap();
    let mut fetcher = Fetcher {
        http: reqwest::Client::new(),
        base_uri: server.uri(),
        service_key: "test".to_owned(),
        rate: ProviderRate::new(KEY_RATE),
        yield_to: Some(yield_to),
        yielded: false,
    };
    let mut state = State::default();
    let now = at("2026-12-04T17:10:00Z");
    state.roll_budget(now);
    let answer = ask_month(
        &mut fetcher,
        &contract,
        &mut state,
        kind,
        month_index("2026-10").unwrap(),
        &["00000".to_owned()],
        now,
    )
    .await
    .unwrap();
    assert!(
        matches!(answer, MonthAnswer::Stopped),
        "the month is dropped whole"
    );
    assert!(fetcher.yielded);
    assert!(
        state.fits(kind),
        "no day's park: asked again after the waiting run"
    );
}
