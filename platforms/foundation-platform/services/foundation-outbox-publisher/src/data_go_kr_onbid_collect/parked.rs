//! A data.go.kr API parked until its quota resets (root ADR-0629, addendum 2026-12-03): when it may be
//! asked again, what the run records and warns of, and when parking fails the run.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use chrono::{DateTime, NaiveTime, Utc};
use outbound_http_infrastructure::{unreachable_warning, Backoff, RateEvidence};

use super::{kst_date, KST_HOURS};

/// How a data.go.kr HTTP 429 that is not the quota's answer is waited out (root ADR-0629, addenda 2026-12-03 b and
/// 2026-12-04 e): it is the API's per-second limit (the portal's code 23, `X-RateLimit-Limit 35`), whose block of
/// about a minute the pace layer's attempts (250 ms, full jitter) never outlast, and which another user of the key
/// shares (2026-12-04: the old gongzzang production's daily batch, 17:00-17:50Z). The standard exponential backoff
/// with full jitter, from 1 s doubling to 32 s, as long as the 429 lasts; the API's rate is cut once per block and
/// held for any `Retry-After` (`ProviderRate::throttled`). Tests wait milliseconds.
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

/// When a parked data.go.kr API may be asked again: the gateway's daily quotas reset at the next KST
/// midnight (root ADR-0629, addendum 2026-12-03).
pub(crate) fn quota_reset(now: DateTime<Utc>) -> DateTime<Utc> {
    (kst_date(now) + chrono::Duration::days(1))
        .and_time(NaiveTime::MIN)
        .and_utc()
        - chrono::Duration::hours(KST_HOURS)
}

/// The run's parked APIs, each with when it may be asked again: an API that gave the day's quota answer
/// (`day`) at the next KST midnight.
pub(crate) fn parked_until(day: &BTreeSet<String>, now: DateTime<Utc>) -> BTreeMap<String, String> {
    let reset = quota_reset(now).to_rfc3339();
    day.iter().map(|api| (api.clone(), reset.clone())).collect()
}

/// The run's warning (`pipes::outcome_warned`, a WARN check): the APIs parked until their quota's reset and the
/// APIs unreachable this run. The run itself stays green.
pub(crate) fn run_warning(
    day: &BTreeSet<String>,
    now: DateTime<Utc>,
    rates: &[RateEvidence],
) -> Option<String> {
    let words: Vec<String> = (!day.is_empty())
        .then(|| {
            format!(
                "provider quota spent, parked until {}: {}",
                quota_reset(now).to_rfc3339(),
                day.iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .into_iter()
        .chain(unreachable_warning(rates))
        .collect();
    (!words.is_empty()).then(|| words.join("; "))
}

/// Whether the run did nothing because its APIs were parked: it landed nothing and every API it planned is
/// parked for the day. Only then does parking end the run (root ADR-0629, addendum 2026-12-03).
pub(crate) fn all_parked<'a>(
    planned: impl IntoIterator<Item = &'a str>,
    day: &BTreeSet<String>,
    landed: bool,
) -> bool {
    let mut planned = planned.into_iter().peekable();
    !landed && planned.peek().is_some() && planned.all(|api| day.contains(api))
}
