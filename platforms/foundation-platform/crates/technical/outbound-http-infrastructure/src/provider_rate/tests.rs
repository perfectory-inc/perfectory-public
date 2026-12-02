use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue};

use super::client_rate_limiter::{ClientRateLimiter, RequestReason};
use super::{ProviderRate, QuotaFields, SlowDown};
use crate::{
    execute_paced, AttemptError, RequestCircuitBreakerPolicy, ResilienceAudit, ResilienceCtx,
    ResiliencePolicy,
};

const QUICK: ResiliencePolicy = ResiliencePolicy {
    connect_timeout: Duration::from_secs(1),
    read_timeout: Duration::from_secs(1),
    total_timeout: Some(Duration::from_secs(1)),
    max_attempts: 3,
    initial_backoff: Duration::from_millis(1),
    max_backoff: Duration::from_millis(2),
    jitter: false,
    circuit_breaker: RequestCircuitBreakerPolicy::DEFAULT,
};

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

#[test]
fn rate_limit_fields_are_read_from_either_spelling() {
    let mut headers = HeaderMap::new();
    assert_eq!(QuotaFields::of(&headers), None);
    headers.insert("X-RateLimit-Limit", HeaderValue::from_static("100000"));
    headers.insert("X-RateLimit-Remaining", HeaderValue::from_static("99981"));
    assert_eq!(
        QuotaFields::of(&headers),
        Some(QuotaFields {
            limit: Some(100_000),
            remaining: Some(99_981),
        })
    );
    let mut draft = HeaderMap::new();
    draft.insert(
        "RateLimit",
        HeaderValue::from_static("\"default\";r=50;t=30"),
    );
    assert_eq!(
        QuotaFields::of(&draft),
        Some(QuotaFields {
            limit: None,
            remaining: Some(50),
        })
    );
}

#[test]
fn statuses_that_mean_slow_down() {
    assert_eq!(
        SlowDown::of_status(reqwest::StatusCode::TOO_MANY_REQUESTS),
        Some(SlowDown::TooManyRequests)
    );
    assert_eq!(
        SlowDown::of_status(reqwest::StatusCode::SERVICE_UNAVAILABLE),
        Some(SlowDown::ServiceUnavailable)
    );
    assert_eq!(SlowDown::of_status(reqwest::StatusCode::FORBIDDEN), None);
    assert_eq!(SlowDown::of_status(reqwest::StatusCode::OK), None);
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

#[tokio::test]
async fn a_paced_call_cuts_the_rate_on_a_throttle_and_not_on_another_failure() {
    let audit = ResilienceAudit::new("test");
    let ctx = ResilienceCtx {
        breaker: None,
        policy: &QUICK,
        audit: &audit,
    };

    let failing_once = AtomicU32::new(0);
    let plain = ProviderRate::new("plain");
    let value = execute_paced(&ctx, &plain, || async {
        if failing_once.fetch_add(1, Ordering::SeqCst) == 0 {
            Err(AttemptError::Retryable {
                message: "a 500".to_owned(),
                retry_after: None,
            })
        } else {
            Ok(7)
        }
    })
    .await;
    assert_eq!(value.ok(), Some(7));
    assert_eq!(plain.evidence().throttles, 0);
    assert_eq!(plain.evidence().limited_to_per_second, None);

    let throttled_once = AtomicU32::new(0);
    let throttled = ProviderRate::new("throttled");
    let value = execute_paced(&ctx, &throttled, || async {
        if throttled_once.fetch_add(1, Ordering::SeqCst) == 0 {
            Err(AttemptError::Throttled {
                message: "code 23".to_owned(),
                slow_down: SlowDown::ProviderCode("23".to_owned()),
                retry_after: None,
            })
        } else {
            Ok(8)
        }
    })
    .await;
    assert_eq!(value.ok(), Some(8));
    let evidence = throttled.evidence();
    assert_eq!(evidence.requests, 2);
    assert_eq!(evidence.throttles, 1);
    assert_eq!(
        evidence.slow_downs_by_reason.get("provider_code_23"),
        Some(&1)
    );
}

#[tokio::test]
async fn a_throttle_on_every_attempt_ends_the_call_after_the_policys_attempts() {
    let audit = ResilienceAudit::new("test");
    let ctx = ResilienceCtx {
        breaker: None,
        policy: &QUICK,
        audit: &audit,
    };
    let rate = ProviderRate::new("always");
    let attempts = AtomicU32::new(0);
    let result: Result<(), _> = execute_paced(&ctx, &rate, || async {
        attempts.fetch_add(1, Ordering::SeqCst);
        Err(AttemptError::Throttled {
            message: "busy".to_owned(),
            slow_down: SlowDown::ServiceUnavailable,
            retry_after: None,
        })
    })
    .await;
    assert!(result.is_err());
    assert_eq!(attempts.load(Ordering::SeqCst), QUICK.max_attempts);
    assert_eq!(rate.evidence().throttles, u64::from(QUICK.max_attempts));
}

#[test]
fn a_retry_after_too_large_for_the_clock_holds_without_overflowing() {
    let rate = ProviderRate::new("huge");
    rate.throttled(SlowDown::TooManyRequests, Some(Duration::MAX));
    assert_eq!(rate.evidence().throttles, 1);
}
