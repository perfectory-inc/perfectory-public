//! Provider-neutral outbound HTTP resilience infrastructure.

mod error;
pub mod provider_rate;
mod request_circuit_breaker;
mod request_resilience;

pub use error::{OutboundFailureClass, OutboundHttpError};
pub use provider_rate::{ProviderRate, QuotaFields, RateEvidence, SlowDown, SlowDownRecord};
pub use request_circuit_breaker::{RequestCircuitBreaker, RequestCircuitBreakerPolicy};
pub use request_resilience::{
    classify_response, classify_status, execute_paced, execute_retryable, execute_single,
    execute_streaming_handshake, redact_transport_error, redact_url_query_secrets,
    shared_http_client, AttemptError, ResilienceAudit, ResilienceCtx, ResilienceEvent,
    ResiliencePolicy, RetryDecision, DATA_GO_KR, DATA_GO_KR_FILE, HUB, ICEBERG, VWORLD_FILE,
    VWORLD_JSON,
};
