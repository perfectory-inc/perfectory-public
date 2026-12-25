use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue};

use crate::{
    execute_paced, quota_fields, AttemptError, ProviderRate, QuotaFields,
    RequestCircuitBreakerPolicy, ResilienceAudit, ResilienceCtx, ResiliencePolicy, SlowDown,
    LOSSES_BEFORE_UNREACHABLE,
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

/// A server on a free local port that drops the first `drops` connections unanswered (the client
/// sees `error sending request`) and answers every later one `200 ok`; returns its URL.
async fn dropping_server(drops: u32) -> Result<String, std::io::Error> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/", listener.local_addr()?);
    tokio::spawn(async move {
        let mut accepted = 0_u32;
        while let Ok((mut socket, _)) = listener.accept().await {
            accepted += 1;
            if accepted <= drops {
                drop(socket);
                continue;
            }
            let mut request = [0_u8; 1024];
            let _ = socket.read(&mut request).await;
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok")
                .await;
        }
    });
    Ok(url)
}

async fn ask(
    ctx: &ResilienceCtx<'_>,
    rate: &ProviderRate,
    http: &reqwest::Client,
    url: &str,
) -> Result<String, crate::OutboundHttpError> {
    execute_paced(ctx, rate, || async {
        let response = http
            .get(url)
            .send()
            .await
            .map_err(|error| AttemptError::transport(format!("lost: {error}"), &error))?;
        response
            .text()
            .await
            .map_err(|error| AttemptError::transport(format!("cut: {error}"), &error))
    })
    .await
}

#[tokio::test]
async fn a_dropped_connection_is_asked_again_past_the_policys_attempts(
) -> Result<(), Box<dyn std::error::Error>> {
    let audit = ResilienceAudit::new("test");
    let ctx = ResilienceCtx {
        breaker: None,
        policy: &QUICK,
        audit: &audit,
    };
    let drops = QUICK.max_attempts + 2;
    let url = dropping_server(drops).await?;
    let http = reqwest::Client::builder()
        .pool_max_idle_per_host(0)
        .build()?;
    let rate = ProviderRate::new("dropping");

    let body = ask(&ctx, &rate, &http, &url).await?;

    assert_eq!(body, "ok");
    let evidence = rate.evidence();
    assert_eq!(evidence.requests, u64::from(drops) + 1);
    assert_eq!(
        evidence.slow_downs_by_reason.get("connection_lost"),
        Some(&u64::from(drops))
    );
    assert!(!evidence.unreachable);
    assert_eq!(rate.lost_in_a_row(), 0, "the answer reset the count");
    Ok(())
}

#[tokio::test]
async fn an_api_whose_connections_all_drop_is_unreachable_and_the_call_ends_unavailable(
) -> Result<(), Box<dyn std::error::Error>> {
    let audit = ResilienceAudit::new("test");
    let ctx = ResilienceCtx {
        breaker: None,
        policy: &QUICK,
        audit: &audit,
    };
    let url = dropping_server(u32::MAX).await?;
    let http = reqwest::Client::builder()
        .pool_max_idle_per_host(0)
        .build()?;
    let rate = ProviderRate::new("gone");

    let Err(error) = ask(&ctx, &rate, &http, &url).await else {
        return Err("a server that drops every connection answered".into());
    };

    assert_eq!(
        error.class(),
        &crate::OutboundFailureClass::ProviderUnavailable
    );
    assert!(error.to_string().contains("unreachable"), "{error}");
    assert!(rate.unreachable());
    let evidence = rate.evidence();
    assert!(evidence.unreachable);
    assert_eq!(evidence.requests, u64::from(LOSSES_BEFORE_UNREACHABLE));
    Ok(())
}

#[tokio::test]
async fn an_answer_between_lost_ones_resets_the_count() {
    let rate = ProviderRate::new("flaky");
    for _ in 1..LOSSES_BEFORE_UNREACHABLE {
        rate.throttled(SlowDown::ConnectionLost, None);
    }
    rate.throttled(SlowDown::ServiceUnavailable, None);
    assert_eq!(rate.lost_in_a_row(), 0, "a 503 is an answer");
    for _ in 1..LOSSES_BEFORE_UNREACHABLE {
        rate.throttled(SlowDown::Timeout, None);
    }
    assert!(!rate.unreachable());
    rate.answered();
    assert_eq!(rate.lost_in_a_row(), 0);
    for _ in 0..LOSSES_BEFORE_UNREACHABLE {
        rate.throttled(SlowDown::Timeout, None);
    }
    assert!(rate.unreachable());
}
