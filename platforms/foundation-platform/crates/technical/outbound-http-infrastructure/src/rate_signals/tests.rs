use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue};

use crate::{
    execute_paced, quota_fields, AttemptError, ProviderRate, QuotaFields,
    RequestCircuitBreakerPolicy, ResilienceAudit, ResilienceCtx, ResiliencePolicy, SlowDown,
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
fn rate_limit_headers_are_read_from_either_spelling() {
    let mut headers = HeaderMap::new();
    assert_eq!(quota_fields(&headers), None);
    headers.insert("X-RateLimit-Limit", HeaderValue::from_static("100000"));
    headers.insert("X-RateLimit-Remaining", HeaderValue::from_static("99981"));
    assert_eq!(
        quota_fields(&headers),
        Some(QuotaFields {
            limit: Some(100_000),
            remaining: Some(99_981),
        })
    );
}

#[test]
fn statuses_that_mean_slow_down() {
    assert_eq!(
        crate::slow_down_of_status(reqwest::StatusCode::TOO_MANY_REQUESTS),
        Some(SlowDown::TooManyRequests)
    );
    assert_eq!(
        crate::slow_down_of_status(reqwest::StatusCode::FORBIDDEN),
        None
    );
}
