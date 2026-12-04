//! The latency probe's own behaviour against local stand-ins: reads in flight at once, cold and
//! warm told apart by legal dong, failures counted by side and class, the preview's
//! `Server-Timing` summarised, and the Worker's CPU read from a Workers analytics stand-in. PNUs
//! sit in the repository-reserved synthetic namespace (`scripts/guard/public-fixture-safety.py`).

use std::io::Write as _;
use std::time::Duration;

use serde_json::json;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::analytics::AnalyticsConfig;
use super::gate;
use super::latency::{self, LatencyConfig, ParsedServerTiming};
use super::load::{self, LoadPlan};
use crate::by_pnu_gateway_contract::{section_pack_policy, ByPnuLane};

/// Three PNUs of one legal dong, then two of another.
const PNUS: [&str; 5] = [
    "9999900000100000000",
    "9999900000100010000",
    "9999900000100020000",
    "9999900001100000000",
    "9999900001100010000",
];
const TIMING: &str = r#"outcome;desc="document", r2;dur=120;desc="gets=5 retries=0", pack-buildings;dur=120;desc="r2-head+range", pack-floors;dur=60;desc="r2-whole", total;dur=140"#;

/// The preview's object path, read from R2: the object side of a fair comparison.
const OBJECT_TIMING: &str = r#"outcome;desc="object", object;desc="r2-object", total;dur=90"#;

fn pnus() -> Vec<String> {
    PNUS.iter().map(|pnu| (*pnu).to_owned()).collect()
}

const BODY: &str = r#"{"pnu":"x","buildings":[]}"#;

fn gzip(bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}

/// Mounts `body` on `server`. With `gzip_when_asked`, a request asking for gzip gets it compressed
/// with `Content-Encoding: gzip` (the Worker passing the member through); every other request
/// gets the plain bytes.
pub(super) async fn answer_on(
    server: &MockServer,
    status: u16,
    delay_ms: u64,
    body: &[u8],
    timing: Option<&str>,
    gzip_when_asked: bool,
) -> anyhow::Result<()> {
    let template = |bytes: Vec<u8>| {
        let answer = ResponseTemplate::new(status)
            .set_body_bytes(bytes)
            .set_delay(Duration::from_millis(delay_ms));
        match timing {
            Some(timing) => answer.insert_header("Server-Timing", timing),
            None => answer,
        }
    };
    if gzip_when_asked {
        Mock::given(method("GET"))
            .and(header("accept-encoding", "gzip"))
            .respond_with(template(gzip(body)?).insert_header("Content-Encoding", "gzip"))
            .with_priority(1)
            .mount(server)
            .await;
    }
    Mock::given(method("GET"))
        .respond_with(template(body.to_vec()))
        .with_priority(2)
        .mount(server)
        .await;
    Ok(())
}

async fn route(status: u16, delay_ms: u64, timing: Option<&str>, gzip: bool) -> MockServer {
    let server = MockServer::start().await;
    answer_on(&server, status, delay_ms, BODY.as_bytes(), timing, gzip)
        .await
        .unwrap_or_else(|error| panic!("{error:#}"));
    server
}

/// A no-gzip sample that held: every read answered, uncompressed, with the same content.
fn no_gzip_held(sent: u64) -> gate::NoGzipEvidence {
    gate::NoGzipEvidence {
        sent,
        answered: sent,
        identity: sent,
        ..gate::NoGzipEvidence::default()
    }
}

fn config(live: &MockServer, pack: &MockServer, concurrency: usize) -> LatencyConfig {
    let work = std::env::temp_dir();
    LatencyConfig {
        lane: ByPnuLane::Building,
        generation: 1,
        live_base_url: live.uri(),
        preview_base_url: pack.uri(),
        equality_evidence: work.join("unused.json"),
        evidence_path: work.join("unused-latency.json"),
        concurrency,
        analytics: None,
        preview_script: "foundation-building-gateway-preview".to_owned(),
        load: None,
        no_gzip_sample_size: 2,
        sample_units: Vec::new(),
        lane_documents: 0,
        baseline: None,
        run: "r".to_owned(),
    }
}

#[test]
fn the_first_read_of_each_legal_dong_is_cold() -> anyhow::Result<()> {
    assert_eq!(
        latency::cold_reads(&pnus(), &[])?,
        vec![true, false, false, true, false]
    );
    Ok(())
}

#[test]
fn server_timing_is_read_as_the_worker_writes_it() {
    assert_eq!(
        latency::parse_server_timing(TIMING),
        ParsedServerTiming {
            outcome: Some("document".to_owned()),
            total_ms: Some(140.0),
            r2_ms: Some(120.0),
            sources: vec!["r2-head+range".to_owned(), "r2-whole".to_owned()],
        }
    );
    // The preview's object path names its one source as `object`.
    assert_eq!(
        latency::parse_server_timing(
            r#"outcome;desc="object", object;desc="r2-object", total;dur=9"#
        )
        .sources,
        vec!["r2-object".to_owned()]
    );
    assert_eq!(
        latency::parse_server_timing(r#"outcome;desc="edge-response", total;dur=7"#),
        ParsedServerTiming {
            outcome: Some("edge-response".to_owned()),
            total_ms: Some(7.0),
            r2_ms: None,
            sources: Vec::new(),
        }
    );
}

/// A cold read counts as a first read only when every section came from R2: an edge copy or a
/// head held in isolate memory was warmed before the run (2026-10-07: 9,952 of 10,000 cold reads
/// were edge copies an earlier run had left).
#[test]
fn a_cold_read_is_a_first_read_only_when_r2_answered_every_section() {
    let path = |sources: &[&str]| {
        gate::cold_read_path(
            &sources
                .iter()
                .map(|source| (*source).to_owned())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(path(&["r2-head+range", "r2-whole"]), gate::COLD_PATH_R2);
    assert_eq!(path(&["edge-answer"]), "edge-copy");
    assert_eq!(path(&["r2-whole", "edge-answer"]), "edge-copy");
    assert_eq!(path(&["memory-head+range"]), "memory");
    assert_eq!(path(&["r2-whole", "memory-whole"]), "memory");
    assert_eq!(path(&[]), "untimed");
}

/// Five PNUs, each route 200 ms slow, four in flight: a sequential probe would take two seconds,
/// this one well under; each read is still timed on its own (at least the route's delay).
#[tokio::test]
async fn reads_run_concurrently_and_are_split_cold_and_warm() -> anyhow::Result<()> {
    let live = route(200, 200, None, false).await;
    let pack = route(200, 200, Some(TIMING), true).await;
    let started = std::time::Instant::now();
    let evidence = latency::probe(&config(&live, &pack, 4), &pnus()).await?;
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(
        (evidence.answered, evidence.mismatched, evidence.failed),
        (5, 0, 0)
    );
    assert_eq!((evidence.cold_answered, evidence.warm_answered), (2, 3));
    // Both cold reads read every section from R2: the cold bound measured first reads.
    assert_eq!(
        evidence.cold_read_paths,
        [(gate::COLD_PATH_R2.to_owned(), 2)].into()
    );
    // This object-side stand-in names no source, as the production route does: unfair.
    assert_eq!(
        evidence.cold_live_read_paths,
        [("untimed".to_owned(), 2)].into()
    );
    assert!(evidence.pack_ms.p50 >= 200.0 && evidence.pack_warm_ms.p50 >= 200.0);
    assert!(evidence.live_ms.p50 >= 200.0 && evidence.live_warm_ms.p50 >= 200.0);
    assert_eq!(evidence.concurrency, 4);
    assert_eq!(evidence.server_timing.answers, 5);
    assert_eq!(evidence.server_timing.total_ms.p50, 140.0);
    assert_eq!(evidence.server_timing.sources.get("r2-whole"), Some(&5));
    // Which path answered, and in which encoding: the pack side passed the member through.
    assert_eq!(
        evidence.server_timing.outcomes,
        [("document".to_owned(), 5)].into()
    );
    assert_eq!(
        evidence.encodings,
        [("live:identity".to_owned(), 5), ("pack:gzip".to_owned(), 5)].into()
    );
    // The no-gzip sample: the first two PNUs, uncompressed, the live route's content.
    let no_gzip = evidence.no_gzip.clone().unwrap_or_default();
    assert_eq!(
        (
            no_gzip.sent,
            no_gzip.answered,
            no_gzip.identity,
            no_gzip.mismatched
        ),
        (2, 2, 2, 0)
    );
    // No analytics: no CPU, and the gate stays shut.
    assert!(evidence.worker_cpu.is_none());
    assert!(!evidence.verdict()?);
    Ok(())
}

#[tokio::test]
async fn failures_are_counted_by_side_and_class() -> anyhow::Result<()> {
    let live = route(200, 0, None, false).await;
    let unavailable = route(
        503,
        0,
        Some(r#"outcome;desc="r2-unavailable", total;dur=6000"#),
        true,
    )
    .await;
    let evidence = latency::probe(&config(&live, &unavailable, 2), &pnus()).await?;
    assert_eq!((evidence.answered, evidence.failed), (0, 5));
    assert_eq!(evidence.failures.get("pack:http-503"), Some(&5));
    assert!(!evidence.failures.keys().any(|key| key.starts_with("live:")));
    assert_eq!(evidence.examples.len(), 5);
    Ok(())
}

/// A pack answer that does not come gzip to a client asking for gzip did not pass the member
/// through: it is a failure, and the gate stays shut however equal the content.
#[tokio::test]
async fn a_pack_answer_that_is_not_gzip_is_a_failure() -> anyhow::Result<()> {
    let live = route(200, 0, None, false).await;
    let plain = route(
        200,
        0,
        Some(r#"outcome;desc="document-decompressed""#),
        false,
    )
    .await;
    let evidence = latency::probe(&config(&live, &plain, 2), &pnus()).await?;
    assert_eq!((evidence.answered, evidence.failed), (0, 5));
    assert_eq!(evidence.failures.get("pack:not-gzip"), Some(&5));
    assert_eq!(evidence.availability, 0.0);
    Ok(())
}

/// The no-gzip sample holds the Worker's decompressing path: an answer that stays gzip, or holds
/// other content, keeps the gate shut.
#[tokio::test]
async fn the_no_gzip_sample_must_answer_uncompressed_and_equal() -> anyhow::Result<()> {
    let live = route(200, 0, None, false).await;
    let always_gzip = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(gzip(BODY.as_bytes())?)
                .insert_header("Content-Encoding", "gzip"),
        )
        .mount(&always_gzip)
        .await;
    let evidence = latency::probe(&config(&live, &always_gzip, 2), &pnus()).await?;
    let no_gzip = evidence.no_gzip.clone().unwrap_or_default();
    assert_eq!((no_gzip.answered, no_gzip.identity), (2, 0));
    let mut full = evidence;
    full.sample_size = u64::try_from(section_pack_policy()?.cutover_gate.latency_sample_size)?;
    full.answered = full.sample_size;
    full.availability = 1.0;
    full.worker_cpu = Some(gate::WorkerCpu {
        requests: 5,
        statuses: [("success".to_owned(), 5)].into(),
        ..gate::WorkerCpu::default()
    });
    full.load = Some(gate::LoadEvidence {
        sent: 5,
        answered: 5,
        availability: 1.0,
        worker_cpu: full.worker_cpu.clone(),
        ..gate::LoadEvidence::default()
    });
    // Analytics covers the whole sample (root ADR-0460), not the five reads the stand-in served.
    let size = full.sample_size;
    if let Some(cpu) = full.worker_cpu.as_mut() {
        cpu.requests = size;
        cpu.statuses = [("success".to_owned(), size)].into();
    }
    // This stand-in names no Server-Timing, so nothing shows its cold reads came from R2: the
    // cold bound measured nothing it can vouch for, and the gate stays shut on that alone.
    full.no_gzip = Some(no_gzip_held(2));
    assert_eq!(
        full.cold_read_paths,
        [("untimed".to_owned(), full.cold_answered)].into()
    );
    assert!(!full.verdict()?, "untimed cold reads passed");
    full.cold_read_paths = [(gate::COLD_PATH_R2.to_owned(), full.cold_answered)].into();
    assert!(
        !full.verdict()?,
        "an object side that named no source passed"
    );
    full.cold_live_read_paths = [(gate::COLD_PATH_R2.to_owned(), full.cold_answered)].into();
    full.no_gzip = Some(no_gzip);
    assert!(!full.verdict()?, "a gzip answer to identity passed");
    full.no_gzip = Some(no_gzip_held(2));
    assert!(full.verdict()?, "{full:?}");

    let other = MockServer::start().await;
    answer_on(&other, 200, 0, BODY.as_bytes(), None, true).await?;
    Mock::given(method("GET"))
        .and(header("accept-encoding", "identity"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"pnu":"y","buildings":[]}"#))
        .with_priority(1)
        .mount(&other)
        .await;
    let evidence = latency::probe(&config(&live, &other, 2), &pnus()).await?;
    let no_gzip = evidence.no_gzip.unwrap_or_default();
    assert_eq!((no_gzip.identity, no_gzip.mismatched), (2, 2));
    Ok(())
}

async fn analytics(groups: serde_json::Value) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"viewer": {"accounts": [{"workersInvocationsAdaptive": groups}]}},
            "errors": null,
        })))
        .mount(&server)
        .await;
    server
}

fn analytics_config(server: &MockServer) -> AnalyticsConfig {
    AnalyticsConfig {
        endpoint: format!("{}/graphql", server.uri()),
        account_id: "account".to_owned(),
        api_token: "token".to_owned(),
        wait: Duration::ZERO,
        poll: Duration::ZERO,
    }
}

/// The CPU the gate holds: the worst group's quantiles, every status counted, and a cut-off
/// (`exceededResources`, error 1102) refusing the gate however fast the reads were.
#[tokio::test]
async fn worker_cpu_is_read_from_analytics_and_gates() -> anyhow::Result<()> {
    let bound = section_pack_policy()?.cutover_gate.worker_cpu_p99_max_ms;
    let live = route(200, 0, Some(OBJECT_TIMING), false).await;
    let pack = route(200, 0, Some(TIMING), true).await;
    let within = analytics(json!([
        {"sum": {"requests": 5}, "dimensions": {"status": "success"},
         "quantiles": {"cpuTimeP50": 1500.0, "cpuTimeP99": bound * 1000.0, "wallTimeP50": 90000.0, "wallTimeP99": 400000.0}},
    ]))
    .await;
    let mut probed = config(&live, &pack, 2);
    probed.analytics = Some(analytics_config(&within));
    let evidence = latency::probe(&probed, &pnus()).await?;
    let cpu = evidence.worker_cpu.clone().unwrap_or_default();
    assert_eq!(
        (cpu.requests, cpu.cpu_p50_ms, cpu.cpu_p99_ms),
        (5, 1.5, bound)
    );
    assert_eq!(cpu.exceeded_resources(), 0);
    assert_eq!(evidence.bound_cpu_p99_ms, bound);
    // Every condition but the sample size (five PNUs, not the contract's) holds.
    let mut full = evidence.clone();
    full.sample_size = u64::try_from(section_pack_policy()?.cutover_gate.latency_sample_size)?;
    full.answered = full.sample_size;
    full.load = Some(gate::LoadEvidence {
        sent: 5,
        answered: 5,
        availability: 1.0,
        worker_cpu: full.worker_cpu.clone(),
        ..gate::LoadEvidence::default()
    });
    // Analytics covers the whole sample (root ADR-0460), not the five reads the stand-in served.
    let size = full.sample_size;
    if let Some(cpu) = full.worker_cpu.as_mut() {
        cpu.requests = size;
        cpu.statuses = [("success".to_owned(), size)].into();
    }
    assert!(full.verdict()?, "{full:?}");
    let mut unread = full.clone();
    unread.no_gzip = None;
    assert!(
        !unread.verdict()?,
        "a probe without the no-gzip sample passed"
    );

    let cut_off = analytics(json!([
        {"sum": {"requests": 4}, "dimensions": {"status": "success"},
         "quantiles": {"cpuTimeP50": 1500.0, "cpuTimeP99": 3000.0, "wallTimeP50": 90000.0, "wallTimeP99": 400000.0}},
        {"sum": {"requests": 1}, "dimensions": {"status": gate::EXCEEDED_RESOURCES},
         "quantiles": {"cpuTimeP50": 10000.0, "cpuTimeP99": 10000.0, "wallTimeP50": 90000.0, "wallTimeP99": 400000.0}},
    ]))
    .await;
    probed.analytics = Some(analytics_config(&cut_off));
    let evidence = latency::probe(&probed, &pnus()).await?;
    let cpu = evidence.worker_cpu.clone().unwrap_or_default();
    assert_eq!((cpu.requests, cpu.exceeded_resources()), (5, 1));
    assert_eq!(cpu.cpu_p99_ms, 10.0);
    let mut full = evidence;
    full.sample_size = u64::try_from(section_pack_policy()?.cutover_gate.latency_sample_size)?;
    full.answered = full.sample_size;
    full.load = Some(gate::LoadEvidence {
        sent: 5,
        answered: 5,
        availability: 1.0,
        worker_cpu: full.worker_cpu.clone(),
        ..gate::LoadEvidence::default()
    });
    assert!(!full.verdict()?, "a cut-off invocation passed");
    Ok(())
}

/// Without the analytics variables (the unit's EnvironmentFile missing), the gate and the canary
/// check refuse before reading anything, and say which file to create.
#[test]
fn missing_analytics_credentials_are_refused_naming_the_file() -> anyhow::Result<()> {
    let names = &section_pack_policy()?.cloudflare_analytics;
    assert!(std::env::var_os(&names.api_token_env).is_none());
    let refused = AnalyticsConfig::required("gate (나)")
        .err()
        .map(|error| format!("{error:#}"))
        .unwrap_or_default();
    assert!(refused.contains(names.env_file()?), "{refused}");
    assert!(refused.contains(&names.api_token_env), "{refused}");
    Ok(())
}

#[tokio::test]
async fn analytics_errors_are_refused_not_read_as_no_cpu() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": null,
            "errors": [{"message": "not authorized"}],
        })))
        .mount(&server)
        .await;
    let live = route(200, 0, None, false).await;
    let pack = route(200, 0, None, true).await;
    let mut probed = config(&live, &pack, 1);
    probed.analytics = Some(analytics_config(&server));
    let refused = latency::probe(&probed, &pnus()[..1]).await;
    assert!(refused.is_err());
    Ok(())
}

/// The load phase paces its requests and sheds what it cannot start: a route slower than the
/// in-flight bound allows loses requests, and they count against availability.
#[tokio::test]
async fn the_load_phase_paces_and_counts_what_it_sheds() -> anyhow::Result<()> {
    let fast = route(200, 0, Some(TIMING), true).await;
    // As many in flight as it sends: nothing is shed however slowly a busy runner answers, so the
    // counts below are exact. Shedding is the slow route's, with its own narrow bound.
    let plan = LoadPlan {
        requests_per_second: 40,
        duration: Duration::from_secs(1),
        max_in_flight: 40,
        draw: load::LOAD_DRAW.to_owned(),
    };
    let client = reqwest::Client::new();
    let url = |pnu: &str| format!("{}/buildings/by-pnu/{pnu}", fast.uri());
    let held = load::run(ByPnuLane::Building, &client, &plan, &pnus(), url, None).await?;
    assert_eq!((held.sent, held.shed, held.answered), (40, 0, 40));
    assert_eq!(held.availability, 1.0);
    assert_eq!(held.server_timing.answers, 40);
    assert_eq!(held.server_timing.outcomes.get("document"), Some(&40));
    assert!(held.worker_cpu.is_none());

    let slow = route(200, 400, None, true).await;
    let url = |pnu: &str| format!("{}/buildings/by-pnu/{pnu}", slow.uri());
    let narrow = LoadPlan {
        max_in_flight: 2,
        ..plan.clone()
    };
    let shed = load::run(ByPnuLane::Building, &client, &narrow, &pnus(), url, None).await?;
    assert!(shed.shed > 0, "{shed:?}");
    assert_eq!(shed.sent + shed.shed, 40);
    assert!(shed.availability < 1.0);

    let failing = route(503, 0, None, true).await;
    let url = |pnu: &str| format!("{}/buildings/by-pnu/{pnu}", failing.uri());
    let failed = load::run(ByPnuLane::Building, &client, &plan, &pnus(), url, None).await?;
    assert_eq!(failed.failures.get("http-503"), Some(&40));
    assert_eq!(failed.availability, 0.0);

    // The load asks for gzip as browsers do; a preview that answers plain bytes fails every read.
    let plain = route(200, 0, None, false).await;
    let url = |pnu: &str| format!("{}/buildings/by-pnu/{pnu}", plain.uri());
    let not_gzip = load::run(ByPnuLane::Building, &client, &plan, &pnus(), url, None).await?;
    assert_eq!(not_gzip.failures.get("not-gzip"), Some(&40));
    Ok(())
}

/// The draw is seeded: the same request number reads the same PNU every run, and the draw
/// repeats legal dongs (cold and warm reads mixed).
#[test]
fn the_load_draw_is_seeded_and_repeats() -> anyhow::Result<()> {
    let first = (0..200)
        .map(|n| load::drawn(load::LOAD_DRAW, n, 5))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let again = (0..200)
        .map(|n| load::drawn(load::LOAD_DRAW, n, 5))
        .collect::<anyhow::Result<Vec<_>>>()?;
    assert_eq!(first, again);
    assert!((0..5).all(|index| first.contains(&index)));
    Ok(())
}

/// A canary step draws by its new version: the same rollout reads the same PNUs at every step,
/// and another rollout reads others, so no rollout meets PNUs an earlier one left warm on the old
/// version alone (2026-10-07: the fixed draw compared warm with cold and failed a healthy step).
#[test]
fn each_rollout_draws_its_own_pnus() -> anyhow::Result<()> {
    let draw = |salt: &str| {
        (0..300)
            .map(|n| load::drawn(salt, n, 10_000))
            .collect::<anyhow::Result<Vec<_>>>()
    };
    let rollout = draw(&load::canary_draw("11111111-1111-4111-8111-111111111111"))?;
    assert_eq!(
        rollout,
        draw(&load::canary_draw("11111111-1111-4111-8111-111111111111"))?
    );
    let other = draw(&load::canary_draw("22222222-2222-4222-8222-222222222222"))?;
    let gate = draw(load::LOAD_DRAW)?;
    let shared = |a: &[usize], b: &[usize]| a.iter().filter(|index| b.contains(index)).count();
    // 300 of 10,000 drawn twice share about 9 by chance; the fixed draw shared all 300.
    assert!(
        shared(&rollout, &other) < 30,
        "{}",
        shared(&rollout, &other)
    );
    assert!(shared(&rollout, &gate) < 30, "{}", shared(&rollout, &gate));
    Ok(())
}

/// The versions a canary step compares, as Cloudflare names them.
const NEW_VERSION: &str = "22222222-2222-4222-8222-222222222222";
const OLD_VERSION: &str = "11111111-1111-4111-8111-111111111111";

/// Pinned reads every one of which answered, each naming the version it was pinned to.
fn pinned_held() -> super::health::Pinned {
    let held = |version: &str| gate::LoadEvidence {
        sent: 300,
        answered: 300,
        availability: 1.0,
        versions: [(version.to_owned(), 300)].into(),
        ..gate::LoadEvidence::default()
    };
    super::health::Pinned {
        old: Some(held(OLD_VERSION)),
        new: held(NEW_VERSION),
    }
}

fn canary() -> anyhow::Result<&'static crate::by_pnu_gateway_contract::CanaryPolicy> {
    use anyhow::Context as _;
    super::super::LANE
        .section_packs()?
        .canary
        .as_ref()
        .context("the building lane names a canary")
}

/// A canary step's verdict: each bound breached alone is named, a healthy step names none.
#[test]
fn a_canary_step_is_judged_on_every_bound() -> anyhow::Result<()> {
    let gate = &section_pack_policy()?.cutover_gate;
    let canary = canary()?;
    let healthy = gate::WorkerCpu {
        requests: 1000,
        cpu_p50_ms: 1.0,
        cpu_p99_ms: gate.worker_cpu_p99_max_ms,
        wall_p50_ms: 200.0,
        wall_p99_ms: 600.0,
        statuses: [("success".to_owned(), 1000)].into(),
        ..gate::WorkerCpu::default()
    };
    let old = healthy.clone();
    let ok_hosts: std::collections::BTreeMap<u16, u64> = [(200, 10_000), (503, 1)].into();
    let pinned = pinned_held();
    let judge_against = |new: &gate::WorkerCpu,
                         old: &gate::WorkerCpu,
                         hosts: &std::collections::BTreeMap<u16, u64>,
                         pinned: &super::health::Pinned| {
        super::health::breaches(new, Some(old), hosts, pinned, NEW_VERSION, canary, gate)
    };
    let judge =
        |new: &gate::WorkerCpu,
         hosts: &std::collections::BTreeMap<u16, u64>,
         pinned: &super::health::Pinned| judge_against(new, &old, hosts, pinned);
    assert!(judge(&healthy, &ok_hosts, &pinned).is_empty());

    let mut cut_off = healthy.clone();
    cut_off
        .statuses
        .insert(gate::EXCEEDED_RESOURCES.to_owned(), 1);
    let mut throwing = healthy.clone();
    throwing
        .statuses
        .insert("scriptThrewException".to_owned(), 5);
    let mut costly = healthy.clone();
    costly.cpu_p99_ms += 0.1;
    let mut slower = healthy.clone();
    slower.wall_p99_ms += gate.slo.latency_max_increase_ms.warm.p99 + 1.0;
    for (label, new) in [
        ("a cut-off", cut_off),
        ("exceptions", throwing),
        ("CPU", costly),
        ("wall time", slower),
    ] {
        assert_eq!(judge(&new, &ok_hosts, &pinned).len(), 1, "{label}");
    }
    let bad_hosts: std::collections::BTreeMap<u16, u64> = [(200, 1000), (503, 10)].into();
    assert_eq!(judge(&healthy, &bad_hosts, &pinned).len(), 1, "5xx");
    // A zone that counted nothing is not a clean zone: the 5xx check was not made.
    let silent = judge(&healthy, &std::collections::BTreeMap::new(), &pinned);
    assert_eq!(silent.len(), 1, "{silent:?}");
    assert!(silent[0].contains("no client responses"), "{silent:?}");
    // An old version analytics counted nothing for is not a clean comparison: the increase
    // bounds were not judged, even though the new version stays under the absolute CPU bound.
    let empty_old = gate::WorkerCpu::default();
    let unjudged = judge_against(&healthy, &empty_old, &ok_hosts, &pinned);
    assert_eq!(unjudged.len(), 1, "{unjudged:?}");
    assert!(unjudged[0].contains("old version"), "{unjudged:?}");
    // A Worker's own 503 is a success invocation: only the pinned reads see it, per version.
    for failing in ["new", "old"] {
        let mut pinned = pinned_held();
        let evidence = if failing == "new" {
            &mut pinned.new
        } else {
            pinned.old.as_mut().unwrap_or_else(|| unreachable!())
        };
        evidence.answered = 299;
        evidence.availability = 299.0 / 300.0;
        evidence.failures = [("http-503".to_owned(), 1)].into();
        let breached = judge(&healthy, &ok_hosts, &pinned);
        assert_eq!(breached.len(), 1, "{failing}: {breached:?}");
        assert!(breached[0].contains(failing), "{breached:?}");
    }

    // Reach is counted from the answers: every one answered 200, but by the old version (a pin
    // the platform did not honour), or naming no version at all, is a step that did not reach.
    for versions in [
        [(OLD_VERSION.to_owned(), 300)].into(),
        std::collections::BTreeMap::new(),
    ] {
        let mut misdirected = pinned_held();
        misdirected.new.versions = versions;
        let breached = judge(&healthy, &ok_hosts, &misdirected);
        assert_eq!(breached.len(), 1, "{breached:?}");
        assert!(
            breached[0].contains("answered by the new version"),
            "{breached:?}"
        );
    }

    // The 2026-10-06 code phase: 300 pinned answers from the new version, analytics (sampled
    // and late) had counted 137 of them. The reads reached it; the rest is judged on the 137.
    let lagging = gate::WorkerCpu {
        requests: 137,
        statuses: [("success".to_owned(), 137)].into(),
        ..healthy.clone()
    };
    assert!(judge(&lagging, &ok_hosts, &pinned).is_empty());
    // An analytics answer that counted almost none of them judges nothing: refused.
    let blind = gate::WorkerCpu {
        requests: 30,
        statuses: [("success".to_owned(), 30)].into(),
        ..healthy.clone()
    };
    assert!(30.0 / 300.0 < canary.analytics_min_coverage);
    let breached = judge(&blind, &ok_hosts, &pinned);
    assert_eq!(breached.len(), 1, "{breached:?}");
    assert!(
        breached[0].contains("Workers analytics counted"),
        "{breached:?}"
    );

    // CPU: the measured code phase (new p99 5.67 ms against old 3.70 ms) holds both bounds; a
    // new version within the absolute bound that adds more than the allowed increase does not.
    let measured_old = gate::WorkerCpu {
        cpu_p99_ms: 3.70,
        ..healthy.clone()
    };
    let measured_new = gate::WorkerCpu {
        cpu_p99_ms: 5.67,
        ..healthy.clone()
    };
    assert!(judge_against(&measured_new, &measured_old, &ok_hosts, &pinned).is_empty());
    let cheap_old = gate::WorkerCpu {
        cpu_p99_ms: 1.0,
        ..healthy.clone()
    };
    let doubled = gate::WorkerCpu {
        cpu_p99_ms: 1.0 + gate.worker_cpu_p99_max_increase_ms + 0.1,
        ..healthy.clone()
    };
    assert!(doubled.cpu_p99_ms <= gate.worker_cpu_p99_max_ms);
    let breached = judge_against(&doubled, &cheap_old, &ok_hosts, &pinned);
    assert_eq!(breached.len(), 1, "{breached:?}");
    assert!(
        breached[0].contains("above the old version's"),
        "{breached:?}"
    );
    Ok(())
}

/// The contract's CPU bound holds the paths measured healthy on 2026-10-06 at the placement the
/// Worker runs at (object path p99 5.67 ms, pack path p99 6.4 ms); the first bound, 5 ms, did not.
#[test]
fn the_cpu_bound_admits_the_measured_healthy_paths() -> anyhow::Result<()> {
    let gate = &section_pack_policy()?.cutover_gate;
    for (path, p99) in [("object path", 5.67), ("pack path", 6.4)] {
        assert!(p99 <= gate.worker_cpu_p99_max_ms, "{path} {p99} ms");
    }
    // The measured increase of the same code moved to Tokyo placement.
    assert!(5.67 - 3.70 <= gate.worker_cpu_p99_max_increase_ms);
    Ok(())
}

/// A planted Workers analytics answer as the 2026-10-06 step saw it: sampled (average interval
/// 1.2) and late (137 of 300 counted). The step reads reach from the pinned answers and passes;
/// the same answer for a step whose answers named another version is refused.
#[tokio::test]
async fn a_sampled_late_analytics_answer_does_not_fail_a_step_that_reached() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    let invocations = |requests: u64, cpu_p99_us: f64, wall_p50_us: f64| {
        json!({
            "data": {"viewer": {"accounts": [{"workersInvocationsAdaptive": [
                {"sum": {"requests": requests}, "avg": {"sampleInterval": 1.2},
                 "dimensions": {"status": "success"},
                 "quantiles": {"cpuTimeP50": 2930.0, "cpuTimeP99": cpu_p99_us,
                               "wallTimeP50": wall_p50_us, "wallTimeP99": 300_000.0}},
            ]}]}},
            "errors": null,
        })
    };
    for (version, answer) in [
        (NEW_VERSION, invocations(137, 5670.0, 93_000.0)),
        (OLD_VERSION, invocations(296, 3700.0, 192_000.0)),
    ] {
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains(version))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains("httpRequestsAdaptiveGroups"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {"viewer": {"zones": [{"httpRequestsAdaptiveGroups": [
                {"count": 601, "dimensions": {"edgeResponseStatus": 200}},
            ]}]}},
            "errors": null,
        })))
        .mount(&server)
        .await;
    let client = reqwest::Client::new();
    let config = analytics_config(&server);
    let judge = |pinned| {
        super::health::check(
            ByPnuLane::Building,
            &client,
            &config,
            NEW_VERSION,
            Some(OLD_VERSION),
            "zone",
            900,
            pinned,
        )
    };
    let report = judge(pinned_held()).await?;
    assert_eq!(report.new.requests, 137);
    assert!((report.new.sample_interval_max - 1.2).abs() < 1e-9);
    assert_eq!(report.reached_new_version, 300);
    assert!(report.passed, "{:?}", report.breaches);

    // The same analytics, but the pinned answers all named the old version: not reached.
    let mut misdirected = pinned_held();
    misdirected.new.versions = [(OLD_VERSION.to_owned(), 300)].into();
    let report = judge(misdirected).await?;
    assert_eq!(report.reached_new_version, 0);
    assert!(!report.passed);
    Ok(())
}

/// Every synthetic read of a step carries the version pin for its own version, and a version that
/// answers 503 shows in its own evidence, not the other's.
#[tokio::test]
async fn a_canary_step_pins_its_reads_to_each_version() -> anyhow::Result<()> {
    const NEW: &str = NEW_VERSION;
    const OLD: &str = OLD_VERSION;
    let version_header = super::super::LANE
        .policy()?
        .version_header
        .clone()
        .unwrap_or_default();
    let worker = &super::super::LANE.policy()?.worker_name;
    let server = MockServer::start().await;
    let pin = |version: &str| format!("{worker}=\"{version}\"");
    Mock::given(method("GET"))
        .and(header(
            super::health::VERSION_OVERRIDE_HEADER,
            pin(NEW).as_str(),
        ))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(header(
            super::health::VERSION_OVERRIDE_HEADER,
            pin(OLD).as_str(),
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(gzip(BODY.as_bytes())?)
                .insert_header("Content-Encoding", "gzip")
                .insert_header(version_header.as_str(), OLD),
        )
        .mount(&server)
        .await;
    // As many in flight as each version sends (20), so none is shed and the counts are exact: with 8,
    // a busy runner's slow answers shed one now and then (merge queue 2026-12-04: 19 of 20).
    let plan = LoadPlan {
        requests_per_second: 20,
        duration: Duration::from_secs(1),
        max_in_flight: 20,
        draw: load::canary_draw(NEW),
    };
    let pinned = super::health::drive(
        ByPnuLane::Building,
        &plan,
        &server.uri(),
        &pnus(),
        NEW,
        Some(OLD),
    )
    .await?;
    assert_eq!(pinned.new.failures.get("http-503"), Some(&20));
    let old = pinned
        .old
        .as_ref()
        .map(|old| (old.answered, old.availability));
    assert_eq!(old, Some((20, 1.0)));
    // Each answer is counted by the version it named.
    let named = pinned.old.as_ref().map(|old| old.versions.clone());
    assert_eq!(named, Some([(OLD.to_owned(), 20)].into()));
    assert!(pinned.new.versions.is_empty());
    // Nothing reached the server unpinned.
    let requests = server.received_requests().await.unwrap_or_default();
    assert_eq!(requests.len(), 40);
    assert!(requests.iter().all(|request| request
        .headers
        .contains_key(super::health::VERSION_OVERRIDE_HEADER)));
    Ok(())
}

/// A canary step without the zone id refuses, naming the variable and the file: its 5xx could not
/// be counted.
#[test]
fn a_canary_step_without_the_zone_refuses() -> anyhow::Result<()> {
    let names = &section_pack_policy()?.cloudflare_analytics;
    assert!(std::env::var_os(&names.zone_id_env).is_none());
    let refused = super::health::required_zone()
        .err()
        .map(|error| format!("{error:#}"))
        .unwrap_or_default();
    assert!(refused.contains(&names.zone_id_env), "{refused}");
    assert!(refused.contains(names.env_file()?), "{refused}");
    Ok(())
}

/// A pack-only lane (root ADR-0190) is timed against another lane's live preview, whose documents
/// are not its own: its preview's answers are held to the documents its packs hold, and only the
/// baseline lane's request path is read on the live side.
#[tokio::test]
async fn a_pack_only_lanes_answers_are_held_to_its_packs_not_to_the_baseline() -> anyhow::Result<()>
{
    use anyhow::Context as _;
    let lane = ByPnuLane::named("unit-price")?.context("the contract names the unit-price lane")?;
    let live = route(200, 0, Some(OBJECT_TIMING), true).await;
    let pack = route(200, 0, Some(TIMING), true).await;
    let held_to = |body: &str| -> anyhow::Result<latency::Baseline> {
        let digest = latency::normalized_digest(body.as_bytes())?;
        Ok(latency::Baseline {
            lane: ByPnuLane::Building,
            prefix: ByPnuLane::Building.policy()?.request_path.prefix.clone(),
            generation: Some(1),
            expected: pnus().into_iter().map(|pnu| (pnu, digest)).collect(),
        })
    };
    let mut config = config(&live, &pack, 4);
    config.lane = lane;
    // The preview answers what the baseline answers, which is not what the packs hold.
    config.baseline = Some(held_to(r#"{"pnu":"x","units":[]}"#)?);
    let evidence = latency::probe(&config, &pnus()).await?;
    assert_eq!((evidence.answered, evidence.mismatched), (5, 5));
    assert!(!evidence.passed);
    // The preview answers what the packs hold.
    config.baseline = Some(held_to(BODY)?);
    let evidence = latency::probe(&config, &pnus()).await?;
    assert_eq!((evidence.answered, evidence.mismatched), (5, 0));
    assert_eq!(evidence.baseline_lane.as_deref(), Some("building"));
    let baseline_prefix = ByPnuLane::Building.policy()?.request_path.prefix.clone();
    let read = live.received_requests().await.unwrap_or_default();
    assert!(!read.is_empty());
    assert!(read
        .iter()
        .all(|request| request.url.path().starts_with(&baseline_prefix)));
    Ok(())
}

#[tokio::test]
async fn both_sides_of_a_pack_only_gate_read_pack_routes_in_this_runs_scope() -> anyhow::Result<()>
{
    // 2026-10-13: the zoning lane's gate (b) timed its cold R2 reads against the parcel preview's
    // live route, which answered 9,502 of 9,505 cold reads from edge copies an earlier run left.
    let (live, pack) = (MockServer::start().await, MockServer::start().await);
    let parameter = &section_pack_policy()?.preview_query_parameter;
    let mut object_lane = config(&live, &pack, 1);
    object_lane.run = "6a1b".to_owned();
    // A lane with an object path: the object side has no generation, the pack side is scoped.
    assert_eq!(
        latency::live_url(&object_lane, "/buildings/by-pnu/", parameter, PNUS[0]),
        format!("{}/buildings/by-pnu/{}", live.uri(), PNUS[0])
    );
    assert_eq!(
        latency::preview_url(&object_lane, "/buildings/by-pnu/", parameter, PNUS[0]),
        format!(
            "{}/buildings/by-pnu/{}?{parameter}=g1-r6a1b",
            pack.uri(),
            PNUS[0]
        )
    );
    // A pack-only lane: the baseline is its own pack route at the generation it serves, in the
    // same run's scope, so its first read of each document is an R2 read too.
    let mut pack_only = object_lane.clone();
    pack_only.baseline = Some(latency::Baseline {
        lane: ByPnuLane::Building,
        prefix: "/buildings/by-pnu/".to_owned(),
        generation: Some(7),
        expected: std::collections::HashMap::new(),
    });
    assert_eq!(
        latency::live_url(&pack_only, "/buildings/by-pnu/", parameter, PNUS[0]),
        format!(
            "{}/buildings/by-pnu/{}?{parameter}=g7-r6a1b",
            live.uri(),
            PNUS[0]
        )
    );
    Ok(())
}

/// 2026-10-18 18:19Z: a monitor read answered 503 and the report said only `http-503`; the Worker
/// now names the class of every 503 and the failure carries it.
#[tokio::test]
async fn a_503_failure_carries_the_outage_class_the_worker_named() -> anyhow::Result<()> {
    let header_name = section_pack_policy()?.read_path.outage_header.clone();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/named"))
        .respond_with(
            ResponseTemplate::new(503).insert_header(header_name.as_str(), "manifest-unavailable"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/bare"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let client = reqwest::Client::new();
    let class = |url: String| {
        let client = client.clone();
        async move {
            latency::timed_get(ByPnuLane::Building, &client, &url, latency::Accept::Gzip)
                .await
                .err()
                .map(|failure| failure.class)
        }
    };
    assert_eq!(
        class(format!("{}/named", server.uri())).await.as_deref(),
        Some("http-503:manifest-unavailable")
    );
    assert_eq!(
        class(format!("{}/bare", server.uri())).await.as_deref(),
        Some("http-503")
    );
    Ok(())
}
