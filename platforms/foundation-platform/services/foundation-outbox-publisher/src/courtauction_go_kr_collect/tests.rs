use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use chrono::{DateTime, NaiveDate, Utc};
use collection_application::{AskCounts, CourtAuctionSessions};
use serde_json::{json, Value};
use tokio::time::Instant;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_outbox::ObjectStorageService;

use super::{
    appraisal_reports_on, asked_condition, collect, night_summary, objects_of, reach::reach,
    session_pool, source_contract, Asking, FailedPage, Search, SourceContract, Stop,
};
use crate::bronze_line_objects::{JsonLinesWriter, LineObject};

/// A dry run's writer of `search`'s objects into `dir`.
fn dry_objects<'a>(
    search: &'a Search,
    dir: &'a std::path::Path,
) -> anyhow::Result<JsonLinesWriter<'a, PgBronzeIngestUnitOfWork, dyn ObjectStorageService>> {
    objects_of(search, night(), true, || json!({}), dir, None)
}

/// The text of a dry run's object.
fn text_of(dir: &std::path::Path, object: &LineObject) -> anyhow::Result<String> {
    let bytes = std::fs::read(dir.join(object.local_path.as_deref().unwrap_or_default()))?;
    let mut text = String::new();
    std::io::Read::read_to_string(
        &mut flate2::read::GzDecoder::new(bytes.as_slice()),
        &mut text,
    )?;
    Ok(text)
}

// Synthetic only: made-up case numbers and court codes (public repository).

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .map(|value| value.with_timezone(&Utc))
        .unwrap_or_default()
}

/// 02:00 KST on 2099-01-02.
fn night() -> DateTime<Utc> {
    at("2099-01-01T17:00:00Z")
}

fn page_body(rows: usize, total: usize) -> Value {
    let rows = (0..rows)
        .map(|n| json!({"boCd": "B999999", "saNo": format!("2099013000{n:04}"), "maemulSer": "1", "mokmulSer": "1"}))
        .collect::<Vec<_>>();
    json!({"status": 200, "data": {"ipcheck": true, "dma_pageInfo": {"totalCnt": total.to_string()}, "dlt_srchResult": rows}})
}

/// The site's 200 block, as it answered on 2026-10-21 (synthetic message).
fn block_body() -> Value {
    json!({"status": 200, "message": "blocked", "data": {"ipcheck": false}})
}

/// A site whose first page opens a session (a fresh cookie each time) and that answers every
/// search with `pages` pages of `page_size` rows, blocking the first `blocks` searches with
/// `ipcheck=false`.
async fn site(contract: &SourceContract, pages: usize, blocks: usize) -> MockServer {
    let server = MockServer::start().await;
    let opened = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path(contract.collection.session.opening_path.as_str()))
        .respond_with(move |_: &Request| {
            let n = opened.fetch_add(1, Ordering::Relaxed);
            ResponseTemplate::new(200)
                .insert_header("set-cookie", format!("JSESSIONID=s{n}; Path=/").as_str())
        })
        .mount(&server)
        .await;
    let page_size = contract.item_search.page_size as usize;
    let total = pages * page_size;
    let asked = Arc::new(AtomicUsize::new(0));
    Mock::given(method("POST"))
        .respond_with(move |request: &Request| {
            if asked.fetch_add(1, Ordering::Relaxed) < blocks {
                return ResponseTemplate::new(200).set_body_json(block_body());
            }
            let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let page = body["dma_pageInfo"]["pageNo"].as_u64().unwrap_or(1) as usize;
            let rows = if page <= pages { page_size } else { 0 };
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/json;charset=UTF-8")
                .set_body_json(page_body(rows, total))
        })
        .mount(&server)
        .await;
    server
}

/// The contract's asking, with the waits shortened so a test does not sleep for minutes.
fn asking<'a>(
    contract: &SourceContract,
    sessions: &'a dyn CourtAuctionSessions,
    budget: Duration,
) -> anyhow::Result<Asking<'a>> {
    let mut asking = Asking::new(contract, sessions, Instant::now() + budget)?;
    asking.rules.block_waits = vec![Duration::from_millis(1)];
    asking.rules.failure_wait = Duration::from_millis(1);
    Ok(asking)
}

fn conditions(contract: &SourceContract) -> usize {
    contract.item_search.conditions.len() + contract.sale_result_search.conditions.len()
}

#[test]
fn the_contract_holds_every_value_and_the_collector_restates_none() -> anyhow::Result<()> {
    // The endpoints, the opening page and the browser profile live in the
    // contract only; the collector's source naming one of them is a second copy.
    let contract = source_contract()?;
    let source = include_str!("../courtauction_go_kr_collect.rs");
    let restated = |source: &str| -> Vec<String> {
        let mut values = vec![
            contract.base_url.clone(),
            contract.collection.session.opening_path.clone(),
            contract.collection.session.browser_profile.clone(),
        ];
        for search in [&contract.item_search, &contract.sale_result_search] {
            values.push(search.path.clone());
            values.extend(search.headers.values().cloned());
        }
        values.extend(contract.collection.session.headers.values().cloned());
        values
            .into_iter()
            .filter(|value| source.contains(&format!("\"{value}\"")))
            .collect()
    };
    assert_eq!(restated(source), Vec::<String>::new());
    let planted = format!("const PATH: &str = \"{}\";", contract.item_search.path);
    assert_eq!(restated(&planted), vec![contract.item_search.path.clone()]);
    for search in [&contract.item_search, &contract.sale_result_search] {
        assert!(
            contract.collection.pace.contains_key(&search.pace_group),
            "{} names an unknown pace group",
            search.dataset_slug
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_run_reads_every_condition_to_its_last_page_on_browser_sessions() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let server = site(&contract, 3, 0).await;
    let pool = session_pool(&contract, &server.uri())?;
    let asking = asking(&contract, &pool, Duration::from_secs(60))?;
    let (results, stop) = collect(&contract, &asking, night).await?;
    assert_eq!(stop, None);
    assert!(results
        .values()
        .all(|result| result.complete && result.failed.is_empty()));
    let page_size = u64::from(contract.item_search.page_size);
    assert_eq!(
        results["item_search"].rows,
        3 * page_size * contract.item_search.conditions.len() as u64
    );
    let counts = asking.tally.counts();
    assert_eq!(counts.requests as usize, 3 * conditions(&contract));
    assert_eq!((counts.blocks, counts.renewals, counts.failed), (0, 0, 0));
    for request in server.received_requests().await.unwrap_or_default() {
        if request.method.as_str() != "POST" {
            continue;
        }
        assert!(
            request.headers.contains_key("cookie"),
            "a search rides an open session"
        );
        for (name, value) in &contract.collection.session.headers {
            assert_eq!(
                request
                    .headers
                    .get(name.as_str())
                    .and_then(|v| v.to_str().ok()),
                Some(value.as_str())
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn ipcheck_false_renews_the_session_and_the_run_still_completes() -> anyhow::Result<()> {
    // 2026-11-06: the old collector read ipcheck=false as a refusal after 1,528 requests, stopped,
    // and every later run refused to start until a person removed refused.json.
    let contract = source_contract()?;
    let blocks = 7;
    let server = site(&contract, 2, blocks).await;
    let pool = session_pool(&contract, &server.uri())?;
    let asking = asking(&contract, &pool, Duration::from_secs(60))?;
    let (results, stop) = collect(&contract, &asking, night).await?;
    assert_eq!(stop, None);
    assert!(results.values().all(|result| result.complete));
    let counts = asking.tally.counts();
    assert_eq!(
        (counts.blocks, counts.renewals),
        (blocks as u64, blocks as u64)
    );
    assert_eq!(counts.answered as usize, 2 * conditions(&contract));
    // Every renewal opened a fresh session on the site's first page.
    let sessions = pool.sessions();
    assert!(sessions.iter().filter(|s| s.blocked_at.is_some()).count() >= 1);
    let opened = server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.url.path() == contract.collection.session.opening_path)
        .count();
    assert_eq!(opened, sessions.len());
    Ok(())
}

#[tokio::test]
async fn the_time_budget_ends_the_run_incomplete_not_refused() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let server = site(&contract, 2, usize::MAX).await;
    let pool = session_pool(&contract, &server.uri())?;
    let asking = asking(&contract, &pool, Duration::from_millis(200))?;
    let (results, stop) = collect(&contract, &asking, night).await?;
    assert_eq!(stop, Some(Stop::TimeBudget));
    assert!(!results["item_search"].complete);
    let counts = asking.tally.counts();
    assert!(counts.blocks > 0 && counts.answered == 0 && counts.failed == 0);
    Ok(())
}

#[tokio::test]
async fn a_page_that_keeps_failing_is_recorded_and_leaves_the_pass_incomplete() -> anyhow::Result<()>
{
    let contract = source_contract()?;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(header("content-type", "application/json;charset=UTF-8"))
        .respond_with(ResponseTemplate::new(500).set_body_string("oops"))
        .mount(&server)
        .await;
    let pool = session_pool(&contract, &server.uri())?;
    let asking = asking(&contract, &pool, Duration::from_secs(60))?;
    let (results, stop) = collect(&contract, &asking, night).await?;
    assert_eq!(stop, None);
    let item = &results["item_search"];
    assert!(!item.complete);
    assert_eq!(item.failed.len(), contract.item_search.conditions.len());
    assert!(item.failed.iter().all(|page| page.page_no == 1));
    assert_eq!(asking.tally.counts().failed as usize, conditions(&contract));
    Ok(())
}

#[test]
fn the_item_search_asks_the_contracts_fixed_date_range_and_the_result_search_none(
) -> anyhow::Result<()> {
    let contract = source_contract()?;
    let window = contract
        .item_search
        .date_window
        .clone()
        .ok_or_else(|| anyhow::anyhow!("the item search has no date_window"))?;
    let day = NaiveDate::from_ymd_opt(2099, 1, 2).ok_or_else(|| anyhow::anyhow!("date"))?;
    let ymd = |days: i64| {
        (day + chrono::Duration::days(days))
            .format("%Y%m%d")
            .to_string()
    };
    for condition in &contract.item_search.conditions {
        let asked = asked_condition(&contract.item_search, condition, day);
        assert_eq!(
            asked.get(&window.start_field),
            Some(&ymd(-window.days_before))
        );
        assert_eq!(asked.get(&window.end_field), Some(&ymd(window.days_after)));
        assert!(condition
            .iter()
            .all(|(name, value)| asked.get(name) == Some(value)));
    }
    for condition in &contract.sale_result_search.conditions {
        assert_eq!(
            &asked_condition(&contract.sale_result_search, condition, day),
            condition
        );
    }
    Ok(())
}

#[tokio::test]
async fn every_item_search_page_of_a_run_asks_the_same_date_range() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let server = site(&contract, 2, 0).await;
    let pool = session_pool(&contract, &server.uri())?;
    collect(
        &contract,
        &asking(&contract, &pool, Duration::from_secs(60))?,
        night,
    )
    .await?;
    let window = contract
        .item_search
        .date_window
        .clone()
        .ok_or_else(|| anyhow::anyhow!("the item search has no date_window"))?;
    let day = NaiveDate::from_ymd_opt(2099, 1, 2).ok_or_else(|| anyhow::anyhow!("date"))?;
    let expected = asked_condition(
        &contract.item_search,
        &contract.item_search.conditions[0],
        day,
    );
    let mut item_pages = 0;
    for request in server.received_requests().await.unwrap_or_default() {
        if request.url.path() != contract.item_search.path {
            continue;
        }
        let body: Value = serde_json::from_slice(&request.body)?;
        let asked = &body["dma_srchGdsDtlSrchInfo"];
        assert_eq!(
            asked[&window.start_field],
            json!(expected[&window.start_field])
        );
        assert_eq!(asked[&window.end_field], json!(expected[&window.end_field]));
        item_pages += 1;
    }
    assert!(item_pages > 0);
    Ok(())
}

#[test]
fn every_object_records_the_runs_requests_blocks_renewals_and_sessions() {
    // 2026-10-19: the first night's request count had to be estimated from its duration.
    let counts = AskCounts {
        requests: 1_540,
        answered: 1_528,
        blocks: 12,
        renewals: 12,
        ..AskCounts::default()
    };
    let failed_page = FailedPage {
        condition: BTreeMap::new(),
        page_no: 7,
        reason: "Status(500)".to_owned(),
    };
    let summary = night_summary(
        counts,
        &[],
        &BTreeMap::from([("item_search", std::slice::from_ref(&failed_page))]),
        Some(&Stop::TimeBudget),
    );
    assert_eq!(
        summary["failed_pages"]["item_search"][0]["page_no"].as_u64(),
        Some(7)
    );
    assert_eq!(summary["requests_sent"].as_u64(), Some(1_540));
    assert_eq!(summary["asking"]["blocks"].as_u64(), Some(12));
    assert_eq!(summary["asking"]["renewals"].as_u64(), Some(12));
    assert_eq!(summary["stopped"], json!("TimeBudget"));
}

/// A site that opens sessions and answers every 물건상세 with one synthetic photo, blocking the
/// first `blocks` with `ipcheck=false`.
async fn detail_site(contract: &SourceContract, blocks: usize) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(contract.collection.session.opening_path.as_str()))
        .respond_with(
            ResponseTemplate::new(200).insert_header("set-cookie", "JSESSIONID=d; Path=/"),
        )
        .mount(&server)
        .await;
    let asked = Arc::new(AtomicUsize::new(0));
    // A JPEG start (the sniff reads the magic bytes), base64 as the site sends it.
    let photo = "/9j/4AAQ";
    Mock::given(method("POST"))
        .and(path(contract.item_detail.path.as_str()))
        .respond_with(move |_: &Request| {
            if asked.fetch_add(1, Ordering::Relaxed) < blocks {
                return ResponseTemplate::new(200).set_body_json(block_body());
            }
            ResponseTemplate::new(200)
                .set_body_json(json!({"status": 200, "data": {"ipcheck": true,
                "dma_result": {"csPicLst": [{"picFile": photo, "cortAuctnPicSeq": "1"}]}}}))
        })
        .mount(&server)
        .await;
    server
}

fn wanted(sa: &str) -> super::detail::Wanted {
    super::detail::Wanted {
        key: vec!["B999999".into(), sa.into(), "1".into()],
        sale_date: NaiveDate::from_ymd_opt(2099, 1, 15),
        status_code: "0002100001".into(),
        fingerprint: "f".into(),
    }
}

#[tokio::test]
async fn the_details_ride_the_same_pool_a_block_renews_and_photos_become_hashes(
) -> anyhow::Result<()> {
    // The detail phase used to stop the night on its first ipcheck=false.
    let contract = source_contract()?;
    let server = detail_site(&contract, 1).await;
    let pool = session_pool(&contract, &server.uri())?;
    let asking = asking(&contract, &pool, Duration::from_secs(60))?;
    let store = super::detail::PhotoStore {
        prefix: super::detail::photo_prefix(&contract.item_detail)?,
        storage: None,
    };
    let asked = [wanted("20990130000001"), wanted("20990130000002")];
    let dir = tempfile::tempdir()?;
    let search = contract.item_detail.as_search();
    let mut objects = dry_objects(&search, dir.path())?;
    let (result, stop) = super::detail::collect_details(
        &contract,
        &asking,
        asking.deadline,
        &asked,
        &store,
        night,
        &mut objects,
    )
    .await?;
    assert_eq!(stop, None);
    assert_eq!(
        (result.asked, result.failed, result.photos.photos),
        (2, 0, 2)
    );
    assert_eq!(asking.tally.counts().blocks, 1);
    let landed = objects.finish().await?;
    assert_eq!(landed.len(), 1, "both properties inside one interval");
    let text = text_of(dir.path(), &landed[0])?;
    assert_eq!(text.lines().count(), 2);
    assert!(text
        .lines()
        .all(|line| line.contains("sha256:") && !line.contains("/9j/4AAQ")));

    let mut objects = dry_objects(&search, dir.path())?;
    let (result, stop) = super::detail::collect_details(
        &contract,
        &asking,
        Instant::now(),
        &asked,
        &store,
        night,
        &mut objects,
    )
    .await?;
    assert!(objects.finish().await?.is_empty());
    assert_eq!(
        (stop, result.asked),
        (Some(Stop::TimeBudget), 0),
        "the detail deadline ends the asking; the rest is due again next run"
    );
    Ok(())
}

#[tokio::test]
async fn every_search_keeps_its_key_form_and_the_key_names_its_bytes_not_the_run(
) -> anyhow::Result<()> {
    let contract = source_contract()?;
    let dir = tempfile::tempdir()?;
    let detail = contract.item_detail.as_search();
    let mut objects = dry_objects(&detail, dir.path())?;
    objects.push_group(&["{}"]).await?;
    let landed = objects.finish().await?;
    let key = &landed[0].object_key;
    assert!(
        key.ends_with(&format!(
            "/item-detail-part0001--sha256-{}.gz",
            landed[0].checksum_sha256
        )),
        "{key}"
    );
    assert!(
        collection_domain::run_stamp_range(key).is_none(),
        "the key carries no run stamp: {key}"
    );
    assert_eq!(super::file_id(&detail, Some(2)), "item-detail-part0002");
    let notices = contract.sale_notices.as_search();
    assert_eq!(
        super::file_id(&notices, None),
        notices.dataset_slug.replace('_', "-")
    );
    Ok(())
}

/// The writer closes a 물건상세 object every close_after_seconds, and the detail phase ends before
/// the three phases after it start: a night's objects must fit one Silver load's max_objects, or
/// the load falls a night behind every night.
#[test]
fn a_nights_detail_objects_fit_one_silver_load() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let close_after = crate::bronze_line_objects::close_after_seconds()?;
    let phase = contract
        .collection
        .session
        .run_time_budget_seconds
        .saturating_sub(contract.sale_specifications.run_time_budget_seconds)
        .saturating_sub(contract.case_documents.run_time_budget_seconds)
        .saturating_sub(contract.appraisal_reports.run_time_budget_seconds);
    let most = phase / close_after + 1;
    let raw: Value = serde_json::from_str(super::CONTRACT_JSON)?;
    let max_objects = raw["silver_load"]["max_objects"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("silver_load.max_objects"))?;
    assert!(
        most <= max_objects,
        "{most} 물건상세 objects a night (a {phase} s phase closed every {close_after} s) > silver_load.max_objects {max_objects}"
    );
    Ok(())
}

// The reach check (`check-courtauction-go-kr-reach`): before the lane moves to another network, one
// question says whether the site answers that network's address.
#[tokio::test]
async fn the_reach_check_asks_once_and_says_what_the_site_answered() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let server = site(&contract, 3, 0).await;
    let report = reach(&contract, &server.uri()).await?;
    assert_eq!(report["verdict"], "answered");
    assert_eq!(report["rows"], contract.item_search.page_size);
    assert_eq!(report["requests"], 1);
    assert_eq!(report["sessions_opened"], 1);
    let asked = server.received_requests().await.unwrap_or_default();
    let searches = asked.iter().filter(|r| r.method == "POST").count();
    assert_eq!(searches, 1, "one list search, the first page");
    Ok(())
}

// A block is the answer the check reports. The collector would wait, renew the session and ask
// again; the check does neither.
#[tokio::test]
async fn a_blocked_address_is_reported_and_never_asked_again() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let server = site(&contract, 3, 1_000).await;
    let report = reach(&contract, &server.uri()).await?;
    assert_eq!(report["verdict"], "blocked");
    assert_eq!(report["why"], "IpCheck");
    assert_eq!(report["sessions_opened"], 1, "no session is renewed");
    let asked = server.received_requests().await.unwrap_or_default();
    assert_eq!(asked.iter().filter(|r| r.method == "POST").count(), 1);
    assert_eq!(asked.iter().filter(|r| r.method == "GET").count(), 1);
    Ok(())
}

#[test]
fn the_appraisal_reports_are_on_unless_the_lane_says_off() -> anyhow::Result<()> {
    // The AWS lane says off: ca.kapanet.or.kr blocks AWS addresses.
    assert!(appraisal_reports_on(None)?);
    assert!(appraisal_reports_on(Some("on"))?);
    assert!(!appraisal_reports_on(Some("off"))?);
    assert!(appraisal_reports_on(Some("no")).is_err());
    Ok(())
}

/// Made-up answers of the site, the same for the same question; one page, one property, one case document and one
/// dividend list always fail.
struct Answers {
    contract: Value,
    viewer: String,
    asked: std::sync::Mutex<Vec<String>>,
}

impl Answers {
    fn rows_page(rows: &[Value], total: usize) -> Value {
        json!({"ipcheck": true, "dma_pageInfo": {"totalCnt": total.to_string()}, "dlt_srchResult": rows})
    }

    fn listed(n: usize) -> Value {
        // Two properties a case; one is over, one undated.
        json!({"boCd": "B999999", "saNo": format!("2099013000{:04}", n / 2), "maemulSer": (n % 2 + 1).to_string(),
               "mokmulSer": "1", "mulJinYn": if n == 7 { "N" } else { "Y" },
               "maeGiil": if n == 9 { String::new() } else { format!("209901{:02}", 3 + n % 20) },
               "jinstatCd": format!("000210000{}", n % 3), "minmaePrice": n * 1000, "gamevalAmt": "5", "flbdNcnt": n % 4})
    }

    /// The payload of `path` for `body`; none is an HTTP 500.
    fn answer(&self, path: &str, body: &Value) -> Option<Value> {
        let contract = &self.contract;
        let is = |pointer: &str| contract.pointer(pointer).and_then(Value::as_str) == Some(path);
        if is("/item_search/path") {
            let condition = &body["dma_srchGdsDtlSrchInfo"];
            let page = body["dma_pageInfo"]["pageNo"].as_u64()?;
            let auction_40000 = condition["cortAuctnSrchCondCd"] == "0004601"
                && condition["lclDspslGdsLstUsgCd"] == "40000";
            return match page {
                1 => Some(Self::rows_page(
                    &(0..50).map(Self::listed).collect::<Vec<_>>(),
                    73,
                )),
                _ if auction_40000 => None,
                _ => Some(Self::rows_page(
                    &(50..73).map(Self::listed).collect::<Vec<_>>(),
                    73,
                )),
            };
        }
        if is("/sale_result_search/path") {
            let rows = [Self::listed(400), Self::listed(401)];
            return Some(Self::rows_page(&rows, 2));
        }
        if is("/common_codes/path") {
            return Some(json!({"ipcheck": true, "sccdLst": [{"cd": "1"}, {"cd": "2"}]}));
        }
        if is("/sale_notices/courts_path") {
            return Some(
                json!({"ipcheck": true, "result": [{"cortOfcCd": "B999999"}, {"cortOfcCd": "B999998"}]}),
            );
        }
        if is("/sale_notices/list_path") {
            let asked = &body["dma_srchDspslPbanc"];
            let rows = if asked["bidDvsCd"] == "000331" {
                json!([{"cortOfcCd": asked["cortOfcCd"], "dspslDxdyYmd": format!("{}15", asked["srchYmd"].as_str()?),
                        "jdbnCd": "1001", "cortAuctnJdbnNm": "가상1계", "bidDvsCd": "000331"}])
            } else {
                json!([])
            };
            return Some(json!({"ipcheck": true, "dlt_rletDspslPbancLst": rows}));
        }
        if is("/sale_notices/detail_path") {
            return Some(json!({"ipcheck": true, "dma_result": {"n": 1}}));
        }
        if is("/dividend_notices/depts_path") {
            return Some(
                json!({"ipcheck": true, "cortOfcDeptLst": [{"code": "1001"}, {"code": "1002"}, {"code": ""}]}),
            );
        }
        if is("/dividend_notices/list_path") {
            let asked = &body["dma_srchLstprdPbanc"];
            // Both departments name one case; the second names another as well.
            let row = |case: &str| {
                json!({"cortOfcCd": asked["jdbnDeptCortOfcCd"], "csNo": case, "orddcsDvsCd": "1",
                       "dstrtDemnLstprdYmd": "20990301", "userCsNo": "가상"})
            };
            let rows = if asked["jdbnCd"] == "1001" {
                vec![row("20990130009001")]
            } else {
                vec![row("20990130009001"), row("20990130009002")]
            };
            return Some(json!({"ipcheck": true, "dlt_lstprdPbancCorOfc": rows}));
        }
        if is("/dividend_notices/objects_path") {
            let asked = &body["dma_srchDstrtDemnLstDts"];
            let fails = asked["csNo"] == "20990130009002" && asked["cortOfcCd"] == "B999998";
            return (!fails).then(
                || json!({"ipcheck": true, "dlt_dstrtDemnLstDts": [{"dspslObjctSeq": "1"}]}),
            );
        }
        if is("/item_detail/path") {
            let asked = &body["dma_srchGdsDtlSrch"];
            let n = asked["csNo"].as_str()?.get(10..)?.parse::<usize>().ok()? * 2
                + asked["dspslGdsSeq"].as_str()?.parse::<usize>().ok()?;
            return match n {
                11 => None,
                13 => Some(json!({"ipcheck": true, "dma_result": null})),
                _ => {
                    let sale = format!("209901{:02}", 3 + n % 20);
                    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
                    Some(json!({"ipcheck": true, "dma_result": {
                        "csBaseInfo": {"ultmtDvsCd": "000"},
                        "gdsDspslDxdyLst": [{"dxdyYmd": sale, "auctnDxdyRsltCd": ""}],
                        "csPicLst": [
                            {"picFile": png, "cortAuctnPicSeq": "1", "pageSeq": "1", "picTitlNm": "가상"},
                            {"picFile": "not base64 !", "cortAuctnPicSeq": "2"},
                            {"picFile": null, "cortAuctnPicSeq": "3"},
                            {"picFile": "aGVsbG8=", "cortAuctnPicSeq": "4"},
                            {"picFile": png, "cortAuctnPicSeq": "5"}],
                        "dspslGdsDxdyInfo": {
                            "cortOfcCd": asked["cortOfcCd"], "csNo": asked["csNo"], "dspslGdsSeq": asked["dspslGdsSeq"],
                            "realMulKind": if n % 5 == 0 { "2" } else { "1" },
                            "bidDvsCd": if n % 7 == 0 { "000332" } else { "000331" },
                            "dspslDxdyYmd": sale, "bidBgngYmd": "20990104", "orvParam": format!("opaque{n}"),
                            "dspslGdsSpcfcEcdocId": format!("DOC{n}"), "gdsSpcfcWrtYmd": "20981226"}}}))
                }
            };
        }
        if is("/sale_specifications/log/path") {
            let asked = &body["dma_dspslGdsSpecLog"];
            let document = asked["dspslGdsSpcfcEcdocId"].as_str()?;
            return Some(match document {
                "DOC3" => json!({"ipcheck": true, "dma_dspslSpcfcInfo": {}}),
                "DOC4" => {
                    json!({"ipcheck": true, "dma_dspslSpcfcInfo": {"url": "https://elsewhere.invalid/x", "encParam": "x"}})
                }
                _ => {
                    json!({"ipcheck": true, "dma_dspslSpcfcInfo": {"url": format!("{}/viewer", self.viewer), "encParam": document}})
                }
            });
        }
        let documents = contract["case_documents"]["documents"].as_array()?;
        let document = documents.iter().find(|document| document["path"] == path)?;
        let asked = &body[document["request_object"].as_str()?];
        let mut data =
            json!({"ipcheck": true, "dma_csBasInf": {"ultmtDvsCd": "000"}, "of": asked["csNo"]});
        if let Some(field) = document["round_field"].as_str() {
            if asked["csNo"] == "20990130000003" && asked[field] == "1" {
                return None;
            }
            let own = match asked[field].as_str() {
                Some("") => "3",
                Some(round) => round,
                None => return None,
            };
            let key = |pointer: &str| pointer.trim_start_matches("/data/").to_owned();
            let rounds = key(document["rounds_pointer"].as_str()?);
            data[rounds] = json!([{field: "1"}, {field: 2}, {field: "3"}]);
            let answered = key(document["answered_round_pointer"].as_str()?);
            let (object, name) = answered.split_once('/')?;
            data[object] = json!({name: own});
        }
        Some(data)
    }
}

#[async_trait::async_trait]
impl CourtAuctionSessions for Answers {
    async fn send(
        &self,
        request: &collection_application::SiteRequest,
    ) -> Result<
        (
            collection_application::SessionTicket,
            collection_application::SiteReply,
        ),
        collection_application::TransportError,
    > {
        let body = request.body.clone().unwrap_or_default();
        let headers: BTreeMap<_, _> = request.headers.iter().cloned().collect();
        let asked = format!("{} {} {body}", request.path, json!(headers));
        let (status, body) = match self.answer(&request.path, &body) {
            Some(data) => (
                200,
                json!({"status": 200, "message": "가상", "data": data}).to_string(),
            ),
            None => (500, "oops".to_owned()),
        };
        self.asked.lock().unwrap().push(asked);
        let ticket = collection_application::SessionTicket {
            slot: 0,
            generation: 0,
        };
        Ok((ticket, collection_application::SiteReply { status, body }))
    }

    async fn renew(&self, _: collection_application::SessionTicket) {}

    fn sessions(&self) -> Vec<collection_application::SessionRecord> {
        Vec::new()
    }
}

/// The court's viewer: a PDF, a file that is not there, one that is no document, and one it fails on.
async fn viewer() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(|request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
            if request.url.path().ends_with("selectDocVwrInf.on") {
                let document = &body["dma_parm"]["encParam"];
                if document == "DOC6" {
                    return ResponseTemplate::new(500);
                }
                return ResponseTemplate::new(200).set_body_json(json!({"data": {
                    "purposeData": {"purposeCd": "1"},
                    "dma_csInf": {"userCsNo": "2099타경99999", "cortNm": "가상법원", "cortCd": "999999", "rprsClmntNm": "가상"},
                    "dlt_rcrd": [{"ecdocId": document, "ecdocDtlSeq": "1", "docNm": "매각물건명세서", "ofdocNm": "매각물건명세서",
                                  "kofileCrtrYmd": "20981226", "kofileCrtrHm": "2359"}]}}));
            }
            match body["dma_downloadOtpt"]["ecdocLst"][0]["ecdocId"].as_str() {
                Some("DOC8") => ResponseTemplate::new(404),
                Some("DOC12") => ResponseTemplate::new(200).set_body_string("<html>가상</html>"),
                Some("DOC16") => ResponseTemplate::new(503),
                document => ResponseTemplate::new(200)
                    .set_body_bytes(format!("%PDF-1.4\n{}\n%%EOF\n", document.unwrap_or_default())),
            }
        })
        .mount(&server)
        .await;
    server
}

/// Every file under `root`, by its name.
fn files(root: &std::path::Path) -> anyhow::Result<BTreeMap<String, Vec<u8>>> {
    let (mut found, mut folders) = (BTreeMap::new(), vec![root.to_owned()]);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?.path();
            if entry.is_dir() {
                folders.push(entry);
            } else {
                let name = entry.strip_prefix(root)?.to_string_lossy().into_owned();
                found.insert(name, std::fs::read(&entry)?);
            }
        }
    }
    Ok(found)
}

/// The old collector and the engine ask one site, and land the same bytes under the same keys. Temporary.
#[tokio::test]
async fn the_engine_lands_what_the_old_court_collector_landed() -> anyhow::Result<()> {
    use anyhow::Context as _;
    use collect::{
        bronze::Bronze, media_store::MediaStore, recording_ledger::RecordingLedger, seen::Seen,
        sources, sources::court_auction, spec::Mode,
    };
    use foundation_outbox::FileObjectStorage;

    let viewer = viewer().await;
    let mut raw: Value = serde_json::from_str(super::CONTRACT_JSON)?;
    raw["sale_specifications"]["viewer"]["base_url"] = json!(viewer.uri());
    let contract: SourceContract = serde_json::from_value(raw.clone())?;
    let site = || Answers {
        contract: raw.clone(),
        viewer: viewer.uri(),
        asked: std::sync::Mutex::default(),
    };
    let (old_site, new_site) = (site(), site());
    let dir = tempfile::tempdir()?;
    let (old_root, new_root) = (dir.path().join("old"), dir.path().join("new"));
    let out = dir.path().join("out");
    let today = NaiveDate::from_ymd_opt(2099, 1, 2).context("a day")?;

    // The old run, in its own order.
    let (ledger, storage) = (
        RecordingLedger::default(),
        FileObjectStorage::new(&old_root)?,
    );
    let live = Some((&ledger, &storage));
    let nothing = json!({});
    let asking = asking(&contract, &old_site, Duration::from_secs(600))?;
    let deadline = asking.deadline;
    let (results, stop) = collect(&contract, &asking, night).await?;
    assert_eq!(stop, None);
    for (role, search) in super::searches(&contract) {
        super::persist(search, &out, &results[role].lines, night(), &nothing, live).await?;
    }
    let (codes, _) = super::codes::collect_codes(&contract, &asking, night).await?;
    let search = contract.common_codes.as_search();
    super::persist(&search, &out, &codes.lines, night(), &nothing, live).await?;
    let (notices, _) =
        super::notices::collect_notices(&contract, &asking, deadline, today, night).await?;
    let search = contract.sale_notices.as_search();
    super::persist(&search, &out, &notices.lines, night(), &nothing, live).await?;
    let known = std::collections::HashSet::new();
    let (dividends, _) = super::dividends::collect_dividends(
        &contract,
        &asking,
        deadline,
        &notices.court_codes,
        Some(&known),
        night,
    )
    .await?;
    let search = contract.dividend_notices.as_search();
    super::persist(&search, &out, &dividends.lines, night(), &nothing, live).await?;

    let item = &contract.item_detail;
    let rules = &contract.collection;
    let lines = &results["item_search"].lines;
    let wanted = super::detail::wanted_from_lines(lines, item, rules);
    let cases = super::cases::cases_of(&wanted);
    let none = std::collections::HashMap::new();
    let asked = super::detail::frontier(wanted, &none, &rules.recrawl, today, item.per_run_limit);
    let store = super::detail::PhotoStore {
        prefix: super::detail::photo_prefix(item)?,
        storage: Some(&storage),
    };
    let search = item.as_search();
    let mut writer = objects_of(&search, night(), true, || json!({}), &out, live)?;
    let (details, stop) = super::detail::collect_details(
        &contract,
        &asking,
        deadline,
        &asked,
        &store,
        night,
        &mut writer,
    )
    .await?;
    assert_eq!(stop, None);
    writer.finish().await?;

    let specs = &contract.sale_specifications;
    let wanted = super::specs::frontier(details.specs, [], today, specs.per_run_limit);
    let on = super::specs::SpecAsking {
        specs,
        session_headers: &contract.collection.session.headers,
        gate: &asking.gates[&specs.pace_group],
        http: super::specs::http_client(specs)?,
        prefix: specs.prefix()?,
        storage: Some(MediaStore::of(&storage)),
        captcha_seen: std::sync::atomic::AtomicBool::new(false),
    };
    let (read, _) = super::specs::collect_specs(&on, &asking, deadline, &wanted, night).await?;
    let search = specs.as_search();
    super::persist(&search, &out, &read.lines, night(), &nothing, live).await?;

    let documents = &contract.case_documents;
    let none = std::collections::HashMap::new();
    let asked =
        super::cases::frontier(cases, &none, &rules.recrawl, today, documents.per_run_limit);
    let (read, _) =
        super::cases::collect_case_documents(&contract, &asking, deadline, &asked, night).await?;
    for (document, lines) in documents.documents.iter().zip(&read.lines) {
        let search = document.as_search(&documents.pace_group);
        super::persist(&search, &out, lines, night(), &nothing, live).await?;
    }

    // The engine.
    let mut spec = sources::named("courtauction-go-kr")?.0;
    let session = &mut spec.site.as_mut().context("site")?.session;
    session.block_waits_seconds = vec![0];
    session.failure_wait_seconds = 0;
    let specification = spec.datasets.get_mut("sale_specification");
    if let Mode::Screens(asked) = &mut specification.context("a dataset")?.mode {
        asked.get_mut("viewer").context("the viewer")?["base_url"] = json!(viewer.uri());
    }
    let (new_ledger, new_storage) = (
        RecordingLedger::default(),
        FileObjectStorage::new(&new_root)?,
    );
    let mut outs = court_auction::Outs::default();
    for (slug, dataset) in &spec.datasets {
        let seen = Seen::nothing(slug);
        let mut out = Bronze::new(&spec, dataset, seen, &new_ledger, &new_storage, night());
        out.media = Some(MediaStore::of(&new_storage));
        outs.all.insert(slug.clone(), out);
    }
    let failed = court_auction::collect(&spec, &new_site, &mut outs, night(), night).await;
    let names: Vec<_> = failed.iter().map(|(what, _)| what.as_str()).collect();
    assert_eq!(names, ["item_search"], "{failed:?}");

    let (old, new) = (files(&old_root)?, files(&new_root)?);
    let names = |files: &BTreeMap<String, Vec<u8>>| files.keys().cloned().collect::<Vec<_>>();
    println!("{} files: {:#?}", old.len(), names(&old));
    assert_eq!(names(&old), names(&new));
    assert!(old == new, "the bytes differ");
    assert!(old.len() > 12, "eleven objects, a photo and the PDFs");

    let rows = |ledger: &RecordingLedger| -> anyhow::Result<Vec<String>> {
        let slugs: BTreeMap<_, _> = ledger
            .sources()?
            .into_iter()
            .map(|source| {
                (
                    source.id.to_string(),
                    format!(
                        "{} {:?} {:?}",
                        source.slug, source.auth_kind, source.payload_format
                    ),
                )
            })
            .collect();
        let mut rows: Vec<_> = ledger
            .objects()?
            .iter()
            .map(|object| {
                format!(
                    "{} {} {:?}",
                    slugs[&object.source_catalog_id.to_string()],
                    object.object_key.as_str(),
                    object.size_bytes
                )
            })
            .collect();
        rows.sort();
        Ok(rows)
    };
    assert_eq!(rows(&ledger)?, rows(&new_ledger)?);

    let sent = |site: &Answers| {
        let mut sent = site.asked.lock().unwrap().clone();
        sent.sort();
        sent
    };
    let (old, new) = (sent(&old_site), sent(&new_site));
    println!("{} requests", old.len());
    assert_eq!(old, new);
    Ok(())
}
