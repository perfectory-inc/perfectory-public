//! The pace a collector asks a provider at (root ADR-0629): no fixed spacing anywhere.
//!
//! - [`ProviderRate`]: one provider API's adaptive send rate, the AWS SDK's adaptive retry mode (a
//!   token bucket whose rate follows CUBIC, [`client_rate_limiter`] vendored from
//!   aws-smithy-runtime). It is unlimited until the provider says to slow down, and every wait a
//!   collector has is one of its typed signals: a throttle cuts the rate and holds for the
//!   provider's `Retry-After`, a block waits its stop rule's step and never speeds anything up, a
//!   failure waits the shared [`Backoff`].
//! - [`InFlight`]: how many requests one provider takes at once, Netflix-style AIMD on
//!   tower-resilience-core's `AimdController`, for the collectors that ask in parallel.
//!
//! No HTTP and no I/O: the application layer and the HTTP clients share it.
//! `outbound-http-infrastructure` reads HTTP answers into these signals.

mod backoff;
pub mod client_rate_limiter;
mod in_flight;
mod rate;

pub use backoff::Backoff;
pub use in_flight::{InFlight, InFlightPermit, InFlightRule};
pub use rate::{
    unreachable_warning, AnswerRecord, ApiRates, LearnedRate, OperationEvidence, ProviderRate,
    QuotaFields, RateEvidence, SlowDown, SlowDownRecord, LOSSES_BEFORE_UNREACHABLE,
};
