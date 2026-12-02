//! HTTP answers read into the shared pace's signals (root ADR-0629).
//!
//! The pace itself (`foundation_provider_pace`: the adaptive rate, the in-flight gate, the backoff)
//! has no HTTP; these helpers read a `reqwest` answer or failure into its typed signals, so every
//! client classifies the same way: 429, 503 and 504 slow down, as do a timeout and a lost
//! connection; a block or a refusal never changes the rate.

use foundation_provider_pace::{ProviderRate, QuotaFields, SlowDown};
use reqwest::header::HeaderMap;
use reqwest::StatusCode;

use crate::{classify_response, RetryDecision};

/// The slow-down an HTTP status names, if any: 429, 503, 504.
#[must_use]
pub const fn slow_down_of_status(status: StatusCode) -> Option<SlowDown> {
    SlowDown::of_status_code(status.as_u16())
}

/// The slow-down a transport failure names, if any: a timeout, or a connection that failed, was
/// reset or closed before the answer ended.
#[must_use]
pub fn slow_down_of_transport(error: &reqwest::Error) -> Option<SlowDown> {
    if error.is_timeout() {
        return Some(SlowDown::Timeout);
    }
    if error.is_connect() || error.is_body() || error.is_request() {
        return Some(SlowDown::ConnectionLost);
    }
    None
}

/// The slow-down a failure's chain names: the first transport failure in it that is a timeout or
/// a lost connection. Anything else (a block, a refusal, a parse error) names none.
#[must_use]
pub fn slow_down_in_chain<'a>(
    chain: impl IntoIterator<Item = &'a (dyn std::error::Error + 'static)>,
) -> Option<SlowDown> {
    chain
        .into_iter()
        .filter_map(|error| error.downcast_ref::<reqwest::Error>())
        .find_map(slow_down_of_transport)
}

/// The provider's rate-limit fields on an answer (`X-RateLimit-*`, `RateLimit-*`, `RateLimit`).
#[must_use]
pub fn quota_fields(headers: &HeaderMap) -> Option<QuotaFields> {
    QuotaFields::from_fields(|name| headers.get(name)?.to_str().ok())
}

/// Records one raw HTTP answer on `rate` (root ADR-0629 §4).
///
/// A 2xx lets it grow; 429, 503, 504, a timeout or a lost connection cut it (with the answer's
/// `Retry-After`); anything else (a block, a refusal, a missing page) leaves it as it was.
pub fn record_response(rate: &ProviderRate, sent: &Result<reqwest::Response, reqwest::Error>) {
    match sent {
        Ok(response) if response.status().is_success() => {
            rate.observe(quota_fields(response.headers()));
            rate.answered();
        }
        Ok(response) => {
            if let Some(slow_down) = slow_down_of_status(response.status()) {
                let retry_after = match classify_response(response.status(), response.headers()) {
                    RetryDecision::Retryable { retry_after } => retry_after,
                    RetryDecision::NotRetryable => None,
                };
                rate.throttled(slow_down, retry_after);
            }
        }
        Err(error) => {
            if let Some(slow_down) = slow_down_of_transport(error) {
                rate.throttled(slow_down, None);
            }
        }
    }
}

#[cfg(test)]
mod tests;
