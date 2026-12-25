//! Provider-neutral outbound HTTP resilience infrastructure.

mod error;
mod rate_signals;
mod request_circuit_breaker;
mod request_resilience;

pub use error::{OutboundFailureClass, OutboundHttpError};
pub use foundation_provider_pace::{
    unreachable_warning, ApiRates, Backoff, InFlight, InFlightPermit, InFlightRule, LearnedRate,
    ProviderRate, QuotaFields, RateEvidence, SlowDown, SlowDownRecord, LOSSES_BEFORE_UNREACHABLE,
};
pub use rate_signals::{
    quota_fields, record_response, slow_down_in_chain, slow_down_of_status, slow_down_of_transport,
};
pub use request_circuit_breaker::{RequestCircuitBreaker, RequestCircuitBreakerPolicy};
pub use request_resilience::{
    classify_response, classify_status, execute_paced, execute_retryable, execute_single,
    execute_streaming_handshake, redact_transport_error, redact_url_query_secrets,
    shared_http_client, AttemptError, ResilienceAudit, ResilienceCtx, ResilienceEvent,
    ResiliencePolicy, RetryDecision, DATA_GO_KR, DATA_GO_KR_FILE, HUB, ICEBERG, VWORLD_FILE,
    VWORLD_JSON,
};
