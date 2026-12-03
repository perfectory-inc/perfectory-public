use std::time::Duration;

use tokio::time::Instant;

use super::{ProviderRate, QuotaFields, SlowDown, ANSWERS_KEPT};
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

#[test]
fn after_a_throttle_the_rate_grows_back_with_time() {
    let limiter = ClientRateLimiter::new(0.0);
    let (at, _) = send_at_ten_a_second(&limiter, 0.0, 5);
    limiter.update_rate_limiter(at, true);
    let cut = limiter.fill_rate().unwrap_or_default();
    let mut later = at;
    for _ in 0..100 {
        later += 0.1;
        limiter.update_rate_limiter(later, false);
    }
    assert!(limiter.fill_rate().unwrap_or_default() > cut);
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
