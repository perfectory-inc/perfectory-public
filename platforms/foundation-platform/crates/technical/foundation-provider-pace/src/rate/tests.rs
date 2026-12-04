use std::collections::BTreeMap;
use std::time::Duration;

use tokio::time::Instant;

use super::{ApiRates, LearnedRate, ProviderRate, QuotaFields, SlowDown, ANSWERS_KEPT};
use crate::client_rate_limiter::{ClientRateLimiter, RequestReason};
use crate::Backoff;

/// Ten requests a second for `seconds` from `start`, each answered; returns the last time and how
/// many the limiter let through at once.
fn send_at_ten_a_second(limiter: &ClientRateLimiter, start: f64, seconds: u32) -> (f64, u32) {
    let mut at = start;
    let mut granted = 0;
    for _ in 0..seconds * 10 {
        at += 0.1;
        if limiter
            .acquire_permission_to_send_a_request(at, RequestReason::InitialRequest)
            .is_ok()
        {
            granted += 1;
        }
        limiter.update_rate_limiter(at, false);
    }
    (at, granted)
}

#[test]
fn an_unthrottled_api_is_never_held() {
    let limiter = ClientRateLimiter::new(0.0);
    let (_, granted) = send_at_ten_a_second(&limiter, 0.0, 5);
    assert_eq!(granted, 50);
    assert_eq!(limiter.fill_rate(), None);
}

#[test]
fn a_throttle_cuts_the_rate_below_what_was_sent_and_bounds_the_next_burst() {
    let limiter = ClientRateLimiter::new(0.0);
    let (at, _) = send_at_ten_a_second(&limiter, 0.0, 5);
    limiter.update_rate_limiter(at, true);
    let cut = limiter.fill_rate().unwrap_or_default();
    assert!(
        (5.0..10.0).contains(&cut),
        "the rate after a throttle at ten a second is 0.7 of it, got {cut}"
    );
    let burst = (0..20)
        .filter(|_| {
            limiter
                .acquire_permission_to_send_a_request(at, RequestReason::InitialRequest)
                .is_ok()
        })
        .count();
    assert!(
        (1..20).contains(&burst),
        "a burst right after the throttle gets at most the bucket's capacity, got {burst}"
    );
}

#[tokio::test]
async fn retry_after_holds_the_api_until_it_passed() {
    let rate = ProviderRate::new("item_list");
    rate.acquire().await;
    rate.throttled(SlowDown::TooManyRequests, Some(Duration::from_millis(40)));
    let started = tokio::time::Instant::now();
    rate.acquire().await;
    assert!(started.elapsed() >= Duration::from_millis(40));
    let evidence = rate.evidence();
    assert_eq!(evidence.requests, 2);
    assert_eq!(evidence.throttles, 1);
    assert_eq!(
        evidence.slow_downs_by_reason.get("too_many_requests"),
        Some(&1)
    );
    assert_eq!(evidence.slow_downs.len(), 1);
    assert!(evidence.limited_to_per_second.is_some());
}

#[test]
fn a_retry_after_too_large_for_the_clock_holds_without_overflowing() {
    let rate = ProviderRate::new("huge");
    rate.throttled(SlowDown::TooManyRequests, Some(Duration::MAX));
    assert_eq!(rate.evidence().throttles, 1);
}
#[test]
fn rate_limit_fields_are_read_from_either_spelling() {
    let none = |_: &str| None;
    assert_eq!(QuotaFields::from_fields(none), None);
    let x = |name: &str| match name {
        "x-ratelimit-limit" => Some("100000"),
        "x-ratelimit-remaining" => Some("99981"),
        _ => None,
    };
    assert_eq!(
        QuotaFields::from_fields(x),
        Some(QuotaFields {
            limit: Some(100_000),
            remaining: Some(99_981),
        })
    );
    let draft = |name: &str| (name == "ratelimit").then_some("\"default\";r=50;t=30");
    assert_eq!(
        QuotaFields::from_fields(draft),
        Some(QuotaFields {
            limit: None,
            remaining: Some(50),
        })
    );
}

#[test]
fn status_codes_that_mean_slow_down() {
    assert_eq!(
        SlowDown::of_status_code(429),
        Some(SlowDown::TooManyRequests)
    );
    assert_eq!(
        SlowDown::of_status_code(503),
        Some(SlowDown::ServiceUnavailable)
    );
    assert_eq!(
        SlowDown::of_status_code(504),
        Some(SlowDown::GatewayTimeout)
    );
    assert_eq!(SlowDown::of_status_code(403), None);
    assert_eq!(SlowDown::of_status_code(200), None);
}

#[tokio::test]
async fn a_block_waits_its_step_and_changes_no_rate() {
    let rate = ProviderRate::new("site");
    rate.acquire().await;
    let started = Instant::now();
    rate.wait_after_block(Duration::from_millis(30), started + Duration::from_secs(5))
        .await;
    assert!(started.elapsed() >= Duration::from_millis(30));
    let evidence = rate.evidence();
    assert_eq!((evidence.blocks, evidence.throttles), (1, 0));
    assert_eq!(
        evidence.limited_to_per_second, None,
        "a block never limits or speeds the rate"
    );
}

#[tokio::test]
async fn a_wait_never_runs_past_the_deadline() {
    let rate = ProviderRate::new("site");
    let started = Instant::now();
    let deadline = started + Duration::from_millis(20);
    rate.wait_after_block(Duration::from_secs(300), deadline)
        .await;
    let backoff = Backoff {
        initial: Duration::from_secs(60),
        max: Duration::from_secs(60),
        jitter: false,
    };
    rate.wait_after_failure(&backoff, 1, deadline).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(rate.evidence().failures, 1);
}

#[tokio::test]
async fn a_send_token_past_the_deadline_is_not_waited_for() {
    let rate = ProviderRate::new("held");
    rate.throttled(SlowDown::TooManyRequests, Some(Duration::from_secs(60)));
    let deadline = Instant::now() + Duration::from_millis(10);
    assert!(!rate.acquire_by(deadline).await);
    assert_eq!(rate.requests(), 0);
}

#[test]
fn the_backoff_is_exponential_capped_and_honours_retry_after() {
    let backoff = Backoff {
        initial: Duration::from_millis(250),
        max: Duration::from_secs(5),
        jitter: false,
    };
    assert_eq!(backoff.delay(1, None), Duration::from_millis(250));
    assert_eq!(backoff.delay(3, None), Duration::from_secs(1));
    assert_eq!(backoff.delay(10, None), Duration::from_secs(5));
    assert_eq!(
        backoff.delay(1, Some(Duration::from_secs(9))),
        Duration::from_secs(9)
    );
    let jittered = Backoff {
        jitter: true,
        ..backoff
    };
    assert!(jittered.delay(3, None) <= Duration::from_secs(1));
}

#[test]
fn each_operation_of_a_shared_rate_keeps_its_429s_and_the_fields_that_led_to_them() {
    // Root ADR-0629, addendum 2026-12-04: the key's one rate named no API, so the gateway's penalty
    // could not be timed per API.
    let rate = ProviderRate::new("key");
    let fields = |remaining| {
        Some(QuotaFields {
            limit: Some(35),
            remaining: Some(remaining),
        })
    };
    for remaining in (0..50).rev() {
        rate.observe_answer("a", 200, fields(remaining));
    }
    rate.observe_answer("b", 200, None);
    rate.observe_answer("a", 429, fields(0));
    rate.observe_answer("a", 429, None);
    rate.observe_answer("a", 200, fields(34));
    rate.observe_answer("a", 200, fields(33));
    let evidence = rate.evidence();
    let a = &evidence.operations["a"];
    assert_eq!((a.answers, a.too_many_requests), (54, 2));
    assert_eq!(a.answers_before_first_too_many, Some(50));
    assert!(a.first_too_many_at_seconds <= a.last_too_many_at_seconds);
    assert!(a.first_answer_after_too_many_at_seconds >= a.last_too_many_at_seconds);
    assert_eq!(a.limits_seen.iter().copied().collect::<Vec<_>>(), [35]);
    assert_eq!(a.lowest_remaining, Some(0));
    assert_eq!(a.answers_to_first_too_many.len(), ANSWERS_KEPT, "bounded");
    assert_eq!(
        a.answers_to_first_too_many
            .back()
            .map(|answer| answer.status),
        Some(429)
    );
    assert_eq!(evidence.operations["b"].too_many_requests, 0);
    assert_eq!(
        evidence.quota,
        fields(33),
        "the rate keeps the latest fields"
    );
    assert!(ProviderRate::new("unnamed")
        .evidence()
        .operations
        .is_empty());
}

#[test]
fn after_a_throttle_the_rate_holds_below_it_and_never_probes_up() {
    // Root ADR-0629, addendum 2026-12-04 f: data.go.kr answers a rate past ~35/s with a block of a minute
    // (land_trade, 2026-12-04: 38 answers at 40/s, then 429 for 60 s), so each upward probe costs that minute.
    let limiter = ClientRateLimiter::new(0.0);
    let (at, _) = send_at_ten_a_second(&limiter, 0.0, 5);
    limiter.update_rate_limiter(at, true);
    let hold = limiter.fill_rate().unwrap_or_default();
    let (at, _) = send_at_ten_a_second(&limiter, at, 60);
    assert!(
        limiter.fill_rate().unwrap_or_default() <= hold,
        "a minute of answers grows no rate past the hold"
    );
    let max_rate = limiter.trip_rate().unwrap_or_default();
    assert!(max_rate.mul_add(0.7, -hold).abs() < 1e-9 && at > 0.0);
}

const fn limit(per_second: u64) -> QuotaFields {
    QuotaFields {
        limit: Some(per_second),
        remaining: None,
    }
}

#[test]
fn a_stated_limit_caps_the_rate_below_it_from_the_next_request() {
    // Root ADR-0629, addendum 2026-12-05 g: data.go.kr states `X-RateLimit-Limit 35` on each API's answers and
    // blocks the API for a minute past about 38 a second; the rate never probes past 0.7 of the stated limit.
    let fast = ClientRateLimiter::new(0.0);
    fast.cap(0.0, 35.0);
    let mut sent = 0_u32;
    for millisecond in 0..60_000_u32 {
        let at = f64::from(millisecond) / 1000.0;
        if fast
            .acquire_permission_to_send_a_request(at, RequestReason::InitialRequest)
            .is_ok()
        {
            sent += 1;
            fast.update_rate_limiter(at, false);
        }
    }
    let per_second = f64::from(sent) / 60.0;
    assert!(
        per_second <= 35.0_f64.mul_add(0.7, 0.5),
        "{per_second} a second past the ceiling"
    );
    assert!(
        per_second >= 35.0 * 0.7 * 0.9,
        "{per_second} a second: the ceiling is used"
    );
    assert_eq!(fast.trip_rate(), None, "a stated limit is not a throttle");
}

#[test]
fn a_run_starts_at_the_ceiling_of_each_api_s_carried_limit_and_learns_the_stated_one() {
    let rate = ProviderRate::new("land_trade");
    assert!(
        rate.evidence().limited_to_per_second.is_none(),
        "unlimited until told"
    );
    rate.observe(Some(limit(35)));
    let ceiling = rate.evidence().limited_to_per_second.unwrap_or_default();
    assert!((ceiling - 24.5).abs() < 1e-9, "{ceiling}");
    assert_eq!(rate.learned(), Some(LearnedRate { per_second: 35.0 }));
    rate.answered();
    rate.throttled(SlowDown::TooManyRequests, None);
    assert_eq!(
        rate.learned(),
        Some(LearnedRate { per_second: 35.0 }),
        "a co-user's throttle holds this run only: the next run starts from the stated limit again"
    );
    let next = ProviderRate::resume("land_trade", rate.learned());
    assert!(
        (next.evidence().limited_to_per_second.unwrap_or_default() - 24.5).abs() < 1e-9,
        "the next run starts at the ceiling, not past it: no minute's block to find the limit"
    );
}

#[test]
fn the_slowest_api_of_a_key_holds_only_itself() {
    // Onbid 2026-12-04: one key rate held every API at item_bid_result's limit after its one throttle.
    let mut rates = ApiRates::resume(BTreeMap::from([(
        "item_bid_result".to_owned(),
        LearnedRate { per_second: 10.0 },
    )]));
    rates.rate("item_bid_result").answered();
    rates
        .rate("item_bid_result")
        .throttled(SlowDown::TooManyRequests, None);
    rates.rate("item_list").observe(Some(limit(35)));
    let limited = |rates: &mut ApiRates, api: &str| {
        rates
            .rate(api)
            .evidence()
            .limited_to_per_second
            .unwrap_or_default()
    };
    assert!(limited(&mut rates, "item_bid_result") < 7.0);
    assert!((limited(&mut rates, "item_list") - 24.5).abs() < 1e-9);
    assert!(rates
        .rate("item_detail")
        .evidence()
        .limited_to_per_second
        .is_none());
    let learned = rates.learned();
    assert!((learned["item_list"].per_second - 35.0).abs() < 1e-9);
    assert!(
        learned.contains_key("item_bid_result"),
        "the carried limit stays"
    );
    assert!(
        !learned.contains_key("item_detail"),
        "nothing learned, nothing carried"
    );
    assert_eq!(rates.evidence().len(), 3);
}

#[test]
fn only_the_first_throttle_after_an_answer_cuts_and_what_is_learned_is_carried() {
    let rate = ProviderRate::new("key");
    rate.answered();
    rate.throttled(SlowDown::TooManyRequests, None);
    let cut = rate.evidence().limited_to_per_second;
    for _ in 0..5 {
        rate.throttled(SlowDown::TooManyRequests, None);
    }
    assert_eq!(
        rate.evidence().limited_to_per_second,
        cut,
        "the block's 429s cut no further"
    );
    assert_eq!(rate.evidence().throttles, 6, "each is still counted");
    let learned = rate.learned();
    assert!(
        learned.is_some(),
        "throttled this run, no limit stated: the throttle's rate"
    );
    let next = ProviderRate::resume("key", learned);
    assert!(
        next.evidence().limited_to_per_second.is_some(),
        "the next run starts limited, not unlimited"
    );
    assert_eq!(ProviderRate::new("key").learned(), None);
}
