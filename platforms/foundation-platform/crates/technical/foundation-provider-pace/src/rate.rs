//! One provider API's adaptive send rate: the AWS SDK's adaptive retry mode (root ADR-0629).
//!
//! No collector waits a fixed spacing. Each provider API of a key (one limit, one `ProviderRate`; a
//! key's APIs are an [`ApiRates`]) sends as fast as its answers come back, never past 0.7 (CUBIC's
//! `BETA`) of the limit the API states in its rate-limit fields, until the provider says to slow
//! down: a throttling answer, a timeout or a lost connection. Then the AWS client rate limiter (a
//! token bucket whose rate follows CUBIC, cut to 0.7 of the measured send rate at the first throttle
//! after an answer, and held there for the rest of the run: a provider that blocks a rate past its
//! limit for a minute makes every upward probe cost that minute; [`crate::client_rate_limiter`],
//! root ADR-0629 addenda f and g) paces every later request of that API, and a `Retry-After` holds
//! the API until it has passed. The API's limit carries to the next run ([`ProviderRate::resume`]),
//! so it starts at its ceiling. As in AWS Retry Behavior 2.1, every attempt takes one send token and
//! every answer updates the rate.
//!
//! The only per-provider numbers are the provider's own: its quota answers and the rate-limit fields
//! it sends (`X-RateLimit-Limit` / `-Remaining`, and the `RateLimit` fields of
//! draft-ietf-httpapi-ratelimit-headers), recorded here so a run's evidence states them.
//!
//! Every other wait a collector has is a typed signal here too: a block waits its stop rule's step
//! ([`ProviderRate::wait_after_block`]) and a failure the shared [`Backoff`]
//! ([`ProviderRate::wait_after_failure`]); neither ever speeds the rate up.
//!
//! A lost answer (a timeout, a connection that failed or broke) is a slow-down like any other, and
//! the caller asks again. After [`LOSSES_BEFORE_UNREACHABLE`] of them in a row, with no answer of any
//! kind between, the API is unreachable for the run ([`ProviderRate::unreachable`]): its collector
//! stops asking it and ends the run with what it has, so one network fault never fails a run.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use crate::client_rate_limiter::{ClientRateLimiter, RequestReason};
use crate::Backoff;

/// Slow-downs kept with their time in the evidence; every one is counted by reason regardless.
const SLOW_DOWNS_KEPT: usize = 100;

/// Answers of one operation kept up to its first HTTP 429: the window its rate-limit fields count.
const ANSWERS_KEPT: usize = 40;

/// About 30 years: the hold a `Retry-After` too large for the clock becomes (tokio's far future).
const FAR_FUTURE: Duration = Duration::from_hours(24 * 365 * 30);

/// Lost answers in a row after which an API is unreachable for the run.
///
/// Root ADR-0629, addendum 2026-12-02. With data.go.kr's backoff that is about a minute or two of
/// waits, plus the requests' own timeouts, before its collector stops asking it.
pub const LOSSES_BEFORE_UNREACHABLE: u32 = 10;

/// Why an answer lowered the rate.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "reason", content = "code", rename_all = "snake_case")]
pub enum SlowDown {
    /// HTTP 429 that is not the day's quota.
    TooManyRequests,
    /// HTTP 503.
    ServiceUnavailable,
    /// HTTP 504, or a gateway's own timeout answer.
    GatewayTimeout,
    /// A provider's own throttling code in a body (data.go.kr `23`, say).
    ProviderCode(String),
    /// The request timed out on our side.
    Timeout,
    /// The connection failed, was reset or closed mid-answer.
    ConnectionLost,
}

impl SlowDown {
    /// The slow-down an HTTP status code names, if any: 429, 503, 504.
    #[must_use]
    pub const fn of_status_code(status: u16) -> Option<Self> {
        match status {
            429 => Some(Self::TooManyRequests),
            503 => Some(Self::ServiceUnavailable),
            504 => Some(Self::GatewayTimeout),
            _ => None,
        }
    }

    /// A timeout or a lost connection: no answer came at all.
    #[must_use]
    pub const fn is_lost_answer(&self) -> bool {
        matches!(self, Self::Timeout | Self::ConnectionLost)
    }

    fn label(&self) -> String {
        match self {
            Self::TooManyRequests => "too_many_requests".to_owned(),
            Self::ServiceUnavailable => "service_unavailable".to_owned(),
            Self::GatewayTimeout => "gateway_timeout".to_owned(),
            Self::ProviderCode(code) => format!("provider_code_{code}"),
            Self::Timeout => "timeout".to_owned(),
            Self::ConnectionLost => "connection_lost".to_owned(),
        }
    }
}

/// The provider's own rate-limit fields on its latest answer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
pub struct QuotaFields {
    /// `X-RateLimit-Limit` or `RateLimit-Limit`: the quota of the window.
    pub limit: Option<u64>,
    /// `X-RateLimit-Remaining`, `RateLimit-Remaining` or the `r` of a `RateLimit` field.
    pub remaining: Option<u64>,
}

impl QuotaFields {
    /// Reads the rate-limit fields of an answer through `field` (a header by its lower-case name);
    /// `None` when it carries none.
    #[must_use]
    pub fn from_fields<'a>(field: impl Fn(&str) -> Option<&'a str>) -> Option<Self> {
        let number = |names: &[&str]| {
            names
                .iter()
                .find_map(|name| field(name).and_then(leading_number))
        };
        let fields = Self {
            limit: number(&["x-ratelimit-limit", "ratelimit-limit"]),
            remaining: number(&["x-ratelimit-remaining", "ratelimit-remaining"]).or_else(|| {
                field("ratelimit")?
                    .split(';')
                    .find_map(|param| param.trim().strip_prefix("r="))
                    .and_then(leading_number)
            }),
        };
        (fields.limit.is_some() || fields.remaining.is_some()).then_some(fields)
    }
}

fn leading_number(value: &str) -> Option<u64> {
    let digits: String = value
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// One slow-down, as the evidence keeps it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SlowDownRecord {
    /// Seconds since the API's first request.
    pub at_seconds: f64,
    /// What the provider answered.
    #[serde(flatten)]
    pub slow_down: SlowDown,
    /// The bucket's rate before (`None`: not limited yet, the answers alone set the pace).
    pub rate_before: Option<f64>,
    /// The bucket's rate after, requests a second.
    pub rate_after: Option<f64>,
    /// The provider's `Retry-After`, seconds.
    pub retry_after_seconds: Option<f64>,
}

/// One answer of an operation, as its evidence keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct AnswerRecord {
    /// Seconds since the rate was made.
    pub at_seconds: f64,
    /// The HTTP status.
    pub status: u16,
    /// The provider's rate-limit fields on it.
    pub quota: Option<QuotaFields>,
}

/// What one operation of a rate came to (root ADR-0629, addendum 2026-12-04 d).
///
/// Its HTTP 429s, their times and the rate-limit fields that led to the first, so a run's evidence
/// measures the provider's block and window.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct OperationEvidence {
    /// Answers of any status.
    pub answers: u64,
    /// HTTP 429 answers.
    pub too_many_requests: u64,
    /// Answers before its first 429.
    pub answers_before_first_too_many: Option<u64>,
    /// When its first 429 came, seconds since the rate was made.
    pub first_too_many_at_seconds: Option<f64>,
    /// When its last 429 came.
    pub last_too_many_at_seconds: Option<f64>,
    /// Its first answer other than 429 after its first 429: the provider's penalty had ended by then.
    pub first_answer_after_too_many_at_seconds: Option<f64>,
    /// Every `X-RateLimit-Limit` it answered with.
    pub limits_seen: BTreeSet<u64>,
    /// The lowest `X-RateLimit-Remaining` it answered with.
    pub lowest_remaining: Option<u64>,
    /// Its last answers up to and including its first 429, oldest first.
    pub answers_to_first_too_many: VecDeque<AnswerRecord>,
}

impl OperationEvidence {
    fn record(&mut self, answer: AnswerRecord) {
        self.answers += 1;
        if let Some(quota) = answer.quota {
            self.limits_seen.extend(quota.limit);
            if let Some(remaining) = quota.remaining {
                self.lowest_remaining = Some(
                    self.lowest_remaining
                        .map_or(remaining, |low| low.min(remaining)),
                );
            }
        }
        if self.first_too_many_at_seconds.is_none() {
            if self.answers_to_first_too_many.len() == ANSWERS_KEPT {
                self.answers_to_first_too_many.pop_front();
            }
            self.answers_to_first_too_many.push_back(answer);
        }
        if answer.status == 429 {
            self.too_many_requests += 1;
            if self.first_too_many_at_seconds.is_none() {
                self.first_too_many_at_seconds = Some(answer.at_seconds);
                self.answers_before_first_too_many = Some(self.answers - 1);
            }
            self.last_too_many_at_seconds = Some(answer.at_seconds);
        } else if self.first_too_many_at_seconds.is_some()
            && self.first_answer_after_too_many_at_seconds.is_none()
        {
            self.first_answer_after_too_many_at_seconds = Some(answer.at_seconds);
        }
    }
}

/// What one API's asking came to in one run.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RateEvidence {
    /// The API.
    pub api: String,
    /// Requests sent, every retry counted.
    pub requests: u64,
    /// Answers that lowered the rate.
    pub throttles: u64,
    /// Blocks: answers a stop rule waited on (they never change the rate).
    pub blocks: u64,
    /// Failures waited on with the shared backoff (they never change the rate).
    pub failures: u64,
    /// Seconds from the first request to the last answer.
    pub active_seconds: f64,
    /// `requests / active_seconds`.
    pub achieved_per_second: f64,
    /// Seconds spent waiting on the limiter or a `Retry-After`.
    pub waited_seconds: f64,
    /// The bucket's rate at the end; `None` when no throttle ever limited the API.
    pub limited_to_per_second: Option<f64>,
    /// Every slow-down counted by reason.
    pub slow_downs_by_reason: BTreeMap<String, u64>,
    /// The first slow-downs, with their time and rates.
    pub slow_downs: Vec<SlowDownRecord>,
    /// The provider's rate-limit fields on its latest answer that had them.
    pub quota: Option<QuotaFields>,
    /// The run stopped asking the API: its answers were lost [`LOSSES_BEFORE_UNREACHABLE`] times in
    /// a row.
    pub unreachable: bool,
    /// Each operation's answers, when the caller names them ([`ProviderRate::observe_answer`]).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub operations: BTreeMap<String, OperationEvidence>,
}

/// What a run tells its operator of the APIs it stopped asking because they were unreachable
/// (root ADR-0629, addendum 2026-12-02); none when every API answered.
#[must_use]
pub fn unreachable_warning(evidence: &[RateEvidence]) -> Option<String> {
    let apis: Vec<&str> = evidence
        .iter()
        .filter(|api| api.unreachable)
        .map(|api| api.api.as_str())
        .collect();
    (!apis.is_empty()).then(|| {
        format!(
            "unreachable this run, asked again next run: {}",
            apis.join(", ")
        )
    })
}

#[derive(Debug, Default)]
struct Tally {
    requests: u64,
    throttles: u64,
    blocks: u64,
    failures: u64,
    first_request: Option<Instant>,
    last_answer: Option<Instant>,
    waited: Duration,
    not_before: Option<Instant>,
    by_reason: BTreeMap<String, u64>,
    slow_downs: Vec<SlowDownRecord>,
    quota: Option<QuotaFields>,
    /// Lost answers since the last answer of any kind.
    lost_in_a_row: u32,
    operations: BTreeMap<String, OperationEvidence>,
    /// A throttle came since the last answer: the provider's block is on.
    in_trip: bool,
    /// The limit the API stated on its latest answer that had one (`X-RateLimit-Limit`).
    stated_limit: Option<u64>,
}

/// What a run learned of one API's limit, carried to the next run in the collector's state (root
/// ADR-0629, addendum 2026-12-05 g): the limit the API states, else the rate it last throttled at.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct LearnedRate {
    /// Requests a second.
    pub per_second: f64,
}

/// One provider API's adaptive rate. Shared by every task that asks that API.
#[derive(Debug)]
pub struct ProviderRate {
    api: String,
    origin: Instant,
    limiter: ClientRateLimiter,
    tally: Mutex<Tally>,
}

impl ProviderRate {
    /// A rate for `api`, unlimited until the provider first says to slow down.
    #[must_use]
    pub fn new(api: impl Into<String>) -> Self {
        Self {
            api: api.into(),
            origin: Instant::now(),
            limiter: ClientRateLimiter::new(0.0),
            tally: Mutex::new(Tally::default()),
        }
    }

    /// A rate for `api` that starts at the ceiling of what an earlier run learned of its limit
    /// ([`Self::learned`]), so it never probes past it; with nothing learned, [`Self::new`].
    #[must_use]
    pub fn resume(api: impl Into<String>, learned: Option<LearnedRate>) -> Self {
        let rate = Self::new(api);
        if let Some(learned) = learned {
            rate.limiter.cap(0.0, learned.per_second);
        }
        rate
    }

    /// What this run learned of the API's limit: the limit it stated, else the rate its last
    /// throttle came at; `None` when it did neither.
    #[must_use]
    pub fn learned(&self) -> Option<LearnedRate> {
        #[allow(clippy::cast_precision_loss)]
        let stated = self.tally().stated_limit.map(|limit| limit as f64);
        stated
            .or_else(|| self.limiter.trip_rate())
            .map(|per_second| LearnedRate { per_second })
    }

    /// The API this rate paces.
    #[must_use]
    pub fn api(&self) -> &str {
        &self.api
    }

    fn seconds(&self, at: Instant) -> f64 {
        at.duration_since(self.origin).as_secs_f64()
    }

    fn tally(&self) -> std::sync::MutexGuard<'_, Tally> {
        self.tally.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until the API may send its next request: past any `Retry-After`, and a send token.
    pub async fn acquire(&self) {
        self.acquire_before(None).await;
    }

    /// [`Self::acquire`], unless the wait would end after `deadline`: then it waits nothing and
    /// returns `false`, and the caller leaves the request for a later run.
    #[must_use]
    pub async fn acquire_by(&self, deadline: Instant) -> bool {
        self.acquire_before(Some(deadline)).await
    }

    async fn acquire_before(&self, deadline: Option<Instant>) -> bool {
        let started = Instant::now();
        loop {
            let hold = self
                .tally()
                .not_before
                .filter(|until| *until > Instant::now());
            let wait = match hold {
                Some(until) => until,
                None => match self.limiter.acquire_permission_to_send_a_request(
                    self.seconds(Instant::now()),
                    RequestReason::InitialRequest,
                ) {
                    Ok(()) => break,
                    Err(delay) => Instant::now() + delay,
                },
            };
            if deadline.is_some_and(|deadline| wait > deadline) {
                return false;
            }
            tokio::time::sleep_until(wait).await;
        }
        let now = Instant::now();
        {
            let mut tally = self.tally();
            tally.requests += 1;
            tally.waited += now.duration_since(started);
            tally.first_request.get_or_insert(now);
        }
        true
    }

    /// Records the provider's rate-limit fields of an answer, when it carries any. A stated limit
    /// caps the rate at its ceiling (root ADR-0629, addendum 2026-12-05 g), read as requests a
    /// second: never stricter than the same limit over a longer window.
    pub fn observe(&self, quota: Option<QuotaFields>) {
        let Some(quota) = quota else { return };
        let limit = {
            let mut tally = self.tally();
            tally.quota = Some(quota);
            let limit = quota.limit.filter(|limit| *limit > 0);
            if limit.is_some() {
                tally.stated_limit = limit;
            }
            limit
        };
        if let Some(limit) = limit {
            #[allow(clippy::cast_precision_loss)]
            let per_second = limit as f64;
            self.limiter.cap(self.seconds(Instant::now()), per_second);
        }
    }

    /// Records one answer of `operation`: its status and the provider's rate-limit fields, kept by
    /// operation as well as for the rate ([`Self::observe`]).
    pub fn observe_answer(&self, operation: &str, status: u16, quota: Option<QuotaFields>) {
        let at_seconds = self.seconds(Instant::now());
        self.observe(quota);
        self.tally()
            .operations
            .entry(operation.to_owned())
            .or_default()
            .record(AnswerRecord {
                at_seconds,
                status,
                quota,
            });
    }

    /// A block (a stop rule's signal, root ADR-0629 §4): waits the rule's `step`.
    ///
    /// Never past `deadline`, and it changes no rate. The caller decides what a block means (renew
    /// a session, stop the run); this only waits and counts it.
    pub async fn wait_after_block(&self, step: Duration, deadline: Instant) {
        self.tally().blocks += 1;
        tokio::time::sleep_until(
            Instant::now()
                .checked_add(step)
                .unwrap_or(deadline)
                .min(deadline),
        )
        .await;
    }

    /// A failure that is neither a throttle nor a block (a broken answer, say): waits the shared
    /// [`Backoff`] for the `attempt`-th failure, never past `deadline`, and changes no rate.
    pub async fn wait_after_failure(&self, backoff: &Backoff, attempt: u32, deadline: Instant) {
        self.tally().failures += 1;
        let delay = backoff.delay(attempt, None);
        tokio::time::sleep_until(
            Instant::now()
                .checked_add(delay)
                .unwrap_or(deadline)
                .min(deadline),
        )
        .await;
    }

    /// The provider answered without asking us to slow down; the rate may grow.
    pub fn answered(&self) {
        let now = Instant::now();
        self.limiter.update_rate_limiter(self.seconds(now), false);
        let mut tally = self.tally();
        tally.last_answer = Some(now);
        tally.lost_in_a_row = 0;
        tally.in_trip = false;
    }

    /// The provider asked us to slow down: cut the rate and hold the API for its `Retry-After`.
    pub fn throttled(&self, slow_down: SlowDown, retry_after: Option<Duration>) {
        let now = Instant::now();
        let rate_before = self.limiter.fill_rate();
        // Only the first throttle after an answer cuts the rate: the ones after it come inside the
        // provider's block, at the pace of the waits, and would teach that pace as the limit (root
        // ADR-0629, addendum 2026-12-04 f).
        let first = !std::mem::replace(&mut self.tally().in_trip, true);
        if first {
            self.limiter.update_rate_limiter(self.seconds(now), true);
        }
        let rate_after = self.limiter.fill_rate();
        let retry_after_seconds = retry_after.map(|delay| delay.as_secs_f64());
        tracing::warn!(
            target: "provider_rate",
            api = %self.api,
            reason = %slow_down.label(),
            rate_before,
            rate_after,
            retry_after_seconds,
            "provider asked to slow down; the API's rate was cut"
        );
        let mut tally = self.tally();
        let at_seconds = tally
            .first_request
            .map_or(0.0, |first| now.duration_since(first).as_secs_f64());
        tally.throttles += 1;
        tally.last_answer = Some(now);
        tally.lost_in_a_row = if slow_down.is_lost_answer() {
            tally.lost_in_a_row.saturating_add(1)
        } else {
            // The provider answered, if only to say slow down.
            0
        };
        *tally.by_reason.entry(slow_down.label()).or_insert(0) += 1;
        if let Some(delay) = retry_after {
            // The provider's delay is honoured; one past what the clock can add holds the API as
            // far ahead as tokio's own far future instead of overflowing.
            let until = now.checked_add(delay).unwrap_or_else(|| now + FAR_FUTURE);
            tally.not_before = Some(tally.not_before.map_or(until, |held| held.max(until)));
        }
        if tally.slow_downs.len() < SLOW_DOWNS_KEPT {
            tally.slow_downs.push(SlowDownRecord {
                at_seconds,
                slow_down,
                rate_before,
                rate_after,
                retry_after_seconds,
            });
        }
    }

    /// One request under this rate, for a collector that keeps its own answer rules.
    ///
    /// Waits for the send token, then an `Ok` lets the rate grow, a failure that `slow_down` names
    /// cuts it, and any other failure (a website's block, say) leaves it as it was (root ADR-0629
    /// §4).
    ///
    /// # Errors
    /// The request's own error, unchanged.
    pub async fn ask<T, E>(
        &self,
        request: impl std::future::Future<Output = Result<T, E>>,
        slow_down: impl FnOnce(&E) -> Option<SlowDown>,
    ) -> Result<T, E> {
        self.acquire().await;
        let result = request.await;
        match &result {
            Ok(_) => self.answered(),
            Err(error) => {
                if let Some(slow_down) = slow_down(error) {
                    self.throttled(slow_down, None);
                }
            }
        }
        result
    }

    /// Requests sent so far, every retry counted.
    #[must_use]
    pub fn requests(&self) -> u64 {
        self.tally().requests
    }

    /// The provider's rate-limit fields on its latest answer that had them.
    #[must_use]
    pub fn quota(&self) -> Option<QuotaFields> {
        self.tally().quota
    }

    /// Lost answers since the last answer of any kind.
    #[must_use]
    pub fn lost_in_a_row(&self) -> u32 {
        self.tally().lost_in_a_row
    }

    /// The API's answers were lost [`LOSSES_BEFORE_UNREACHABLE`] times in a row: the run stops
    /// asking it (one answer of any kind would have reset the count).
    #[must_use]
    pub fn unreachable(&self) -> bool {
        self.lost_in_a_row() >= LOSSES_BEFORE_UNREACHABLE
    }

    /// The run's evidence for this API so far.
    #[must_use]
    pub fn evidence(&self) -> RateEvidence {
        let tally = self.tally();
        let active_seconds = match (tally.first_request, tally.last_answer) {
            (Some(first), Some(last)) => last.saturating_duration_since(first).as_secs_f64(),
            _ => 0.0,
        };
        #[allow(clippy::cast_precision_loss)]
        let achieved_per_second = if active_seconds > 0.0 {
            tally.requests as f64 / active_seconds
        } else {
            0.0
        };
        RateEvidence {
            api: self.api.clone(),
            requests: tally.requests,
            throttles: tally.throttles,
            blocks: tally.blocks,
            failures: tally.failures,
            active_seconds,
            achieved_per_second,
            waited_seconds: tally.waited.as_secs_f64(),
            limited_to_per_second: self.limiter.fill_rate(),
            slow_downs_by_reason: tally.by_reason.clone(),
            slow_downs: tally.slow_downs.clone(),
            quota: tally.quota,
            unreachable: tally.lost_in_a_row >= LOSSES_BEFORE_UNREACHABLE,
            operations: tally.operations.clone(),
        }
    }
}

/// One provider key's rates, one [`ProviderRate`] per API (root ADR-0629, addendum 2026-12-05 g).
///
/// The provider limits each API on its own (data.go.kr, measured: about 35 a second for each RTMS
/// API, 10 for each Onbid API), so the slowest API never holds the others. Each starts from the
/// limit an earlier run learned of its API.
#[derive(Debug, Default)]
pub struct ApiRates {
    carried: BTreeMap<String, LearnedRate>,
    rates: BTreeMap<String, ProviderRate>,
}

impl ApiRates {
    /// The rates of a key whose APIs' limits an earlier run learned ([`Self::learned`]).
    #[must_use]
    pub const fn resume(carried: BTreeMap<String, LearnedRate>) -> Self {
        Self {
            carried,
            rates: BTreeMap::new(),
        }
    }

    /// The rate of `api`, made on its first ask.
    pub fn rate(&mut self, api: &str) -> &ProviderRate {
        let carried = &self.carried;
        self.rates
            .entry(api.to_owned())
            .or_insert_with(|| ProviderRate::resume(api, carried.get(api).copied()))
    }

    /// Whether `api`'s answers were lost too many times in a row this run
    /// ([`ProviderRate::unreachable`]).
    #[must_use]
    pub fn unreachable(&self, api: &str) -> bool {
        self.rates.get(api).is_some_and(ProviderRate::unreachable)
    }

    /// Each API's limit for the next run: what this run learned, else what it was carried.
    #[must_use]
    pub fn learned(&self) -> BTreeMap<String, LearnedRate> {
        let mut learned = self.carried.clone();
        learned.extend(
            self.rates
                .iter()
                .filter_map(|(api, rate)| rate.learned().map(|limit| (api.clone(), limit))),
        );
        learned
    }

    /// Each asked API's evidence for the run.
    #[must_use]
    pub fn evidence(&self) -> Vec<RateEvidence> {
        self.rates.values().map(ProviderRate::evidence).collect()
    }
}

#[cfg(test)]
mod tests;
