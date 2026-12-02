use std::time::Duration;

/// The wait before the next attempt after a failure (the AWS SDK's standard retry backoff).
///
/// Exponential from `initial`, capped at `max`, with full jitter when `jitter` is set, and never
/// earlier than a provider's `Retry-After`. The one backoff every retry in the platform uses: the
/// HTTP executor (`outbound-http-infrastructure`) and the collectors' own failure retries alike.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Backoff {
    /// The wait before the second attempt.
    pub initial: Duration,
    /// The longest wait our own curve reaches.
    pub max: Duration,
    /// Whether to draw the wait uniformly from zero to the curve's value.
    pub jitter: bool,
}

impl Backoff {
    /// The curve's value for a 1-based attempt: `initial * 2^(attempt-1)`, capped at `max`.
    /// Saturating math, so no attempt count overflows.
    #[must_use]
    pub fn base(&self, attempt: u32) -> Duration {
        let multiplier = 1_u32
            .checked_shl(attempt.saturating_sub(1))
            .unwrap_or(u32::MAX);
        self.initial.saturating_mul(multiplier).min(self.max)
    }

    /// The wait after the `attempt`-th failure. A provider's `Retry-After` is a lower bound and is
    /// trusted as it is, even past `max`: the cap is our curve's, not the provider's.
    #[must_use]
    pub fn delay(&self, attempt: u32, retry_after: Option<Duration>) -> Duration {
        let base = self.base(attempt);
        let computed = if self.jitter {
            Self::full_jitter(base)
        } else {
            base
        };
        retry_after.map_or(computed, |server_directed| server_directed.max(computed))
    }

    /// A uniform delay in `[0, base]`, from process-seeded std entropy (`RandomState`): enough to
    /// de-correlate clients, no cryptographic randomness needed and no extra dependency.
    #[must_use]
    pub fn full_jitter(base: Duration) -> Duration {
        use std::hash::{BuildHasher, RandomState};

        let base_nanos = u64::try_from(base.as_nanos()).unwrap_or(u64::MAX);
        if base_nanos == 0 {
            return Duration::ZERO;
        }
        let entropy = RandomState::new().hash_one(());
        // A saturated base keeps the whole entropy range instead of overflowing the `+ 1`.
        if base_nanos == u64::MAX {
            return Duration::from_nanos(entropy);
        }
        Duration::from_nanos(entropy % (base_nanos + 1))
    }
}
