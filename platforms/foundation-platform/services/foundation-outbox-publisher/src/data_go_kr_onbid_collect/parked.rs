//! A data.go.kr API parked until its quota resets (root ADR-0629, addendum 2026-12-03): when it may be
//! asked again, what the run records and warns of, and when parking fails the run.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use chrono::{DateTime, NaiveTime, Utc};
use outbound_http_infrastructure::{unreachable_warning, Backoff, RateEvidence};

use super::{kst_date, KST_HOURS};

/// How a data.go.kr HTTP 429 is waited out before its API is stopped for the run (root ADR-0629, addenda
/// 2026-12-03 b and c): the gateway's 429 is first a window of its rate limit (`X-RateLimit-Limit 35`; the portal's
/// code 23 is its per-second limit), which the pace layer's attempts (250 ms, full jitter) never outlast.
/// RTMS run b76e0131 parked 11 of its 12 APIs after three 429s within 0.1 s, each having answered 38-245
/// calls. The standard exponential backoff with full jitter, [`WINDOW_WAITS`] waits from 1 s doubling
/// (63 s at most in all), the shared rate cut on each 429 and held for any `Retry-After`
/// (`ProviderRate::throttled`); a 429 still there after it stops the API for this run ([`super::GatewayCall::parked`]): the
/// gateway's burst penalty outlasts it (all RTMS APIs are 1,000,000 a day), not the day's quota.
/// Tests wait milliseconds.
pub(super) const WINDOW: Backoff = Backoff {
    initial: if cfg!(test) {
        Duration::from_millis(1)
    } else {
        Duration::from_secs(1)
    },
    max: if cfg!(test) {
        Duration::from_millis(32)
    } else {
        Duration::from_secs(32)
    },
    jitter: true,
};
pub(super) const WINDOW_WAITS: u32 = 6;

/// When a parked data.go.kr API may be asked again: the gateway's daily quotas reset at the next KST
/// midnight (root ADR-0629, addendum 2026-12-03).
pub(crate) fn quota_reset(now: DateTime<Utc>) -> DateTime<Utc> {
    (kst_date(now) + chrono::Duration::days(1))
        .and_time(NaiveTime::MIN)
        .and_utc()
        - chrono::Duration::hours(KST_HOURS)
}

/// What a run's summary records of an API parked only for the run: it is asked again by the next run (root
/// ADR-0629, addendum 2026-12-03 c).
pub(crate) const NEXT_RUN: &str = "the next run";

/// The run's parked APIs, each with when it may be asked again: an API that gave the day's quota answer
/// (`day`) at the next KST midnight, one whose HTTP 429 outlived the backoff (`run`) by the next run.
pub(crate) fn parked_until(
    day: &BTreeSet<String>,
    run: &BTreeSet<String>,
    now: DateTime<Utc>,
) -> BTreeMap<String, String> {
    let reset = quota_reset(now).to_rfc3339();
    run.iter()
        .map(|api| (api.clone(), NEXT_RUN.to_owned()))
        .chain(day.iter().map(|api| (api.clone(), reset.clone())))
        .collect()
}

/// The run's warning (`pipes::outcome_warned`, a WARN check): the APIs parked until their quota's reset, the
/// ones stopped for this run by a 429 that outlived the backoff, and the ones unreachable this run. The run
/// itself stays green.
pub(crate) fn run_warning(
    day: &BTreeSet<String>,
    run: &BTreeSet<String>,
    now: DateTime<Utc>,
    rates: &[RateEvidence],
) -> Option<String> {
    let list = |apis: &BTreeSet<String>| {
        apis.iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let words: Vec<String> = (!day.is_empty())
        .then(|| {
            format!(
                "provider quota spent, parked until {}: {}",
                quota_reset(now).to_rfc3339(),
                list(day)
            )
        })
        .into_iter()
        .chain((!run.is_empty()).then(|| {
            format!(
                "HTTP 429 through the backoff, stopped for this run and asked again next run: {}",
                list(run)
            )
        }))
        .chain(unreachable_warning(rates))
        .collect();
    (!words.is_empty()).then(|| words.join("; "))
}

/// Whether the run did nothing because its APIs were parked: it landed nothing and every API it planned is
/// parked, for the day or for the run. Only then does parking end the run (root ADR-0629, addendum 2026-12-03).
pub(crate) fn all_parked<'a>(
    planned: impl IntoIterator<Item = &'a str>,
    day: &BTreeSet<String>,
    run: &BTreeSet<String>,
    landed: bool,
) -> bool {
    let mut planned = planned.into_iter().peekable();
    !landed && planned.peek().is_some() && planned.all(|api| day.contains(api) || run.contains(api))
}
