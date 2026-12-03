//! A data.go.kr API parked until its quota resets (root ADR-0629, addendum 2026-12-03): when it may be
//! asked again, what the run records and warns of, and when parking fails the run.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveTime, Utc};
use outbound_http_infrastructure::{unreachable_warning, RateEvidence};

use super::{kst_date, KST_HOURS};

/// When a parked data.go.kr API may be asked again: the gateway's daily quotas reset at the next KST
/// midnight (root ADR-0629, addendum 2026-12-03).
pub(crate) fn quota_reset(now: DateTime<Utc>) -> DateTime<Utc> {
    (kst_date(now) + chrono::Duration::days(1))
        .and_time(NaiveTime::MIN)
        .and_utc()
        - chrono::Duration::hours(KST_HOURS)
}

/// The run's parked APIs, each with the time it may be asked again: what its summary records.
pub(crate) fn parked_until(
    parked: &BTreeSet<String>,
    now: DateTime<Utc>,
) -> BTreeMap<String, String> {
    let reset = quota_reset(now).to_rfc3339();
    parked
        .iter()
        .map(|api| (api.clone(), reset.clone()))
        .collect()
}

/// The run's warning (`pipes::outcome_warned`, a WARN check): the APIs parked until their quota's
/// reset and the ones unreachable this run. The run itself stays green.
pub(crate) fn run_warning(
    parked: &BTreeSet<String>,
    now: DateTime<Utc>,
    rates: &[RateEvidence],
) -> Option<String> {
    let words: Vec<String> = (!parked.is_empty())
        .then(|| {
            format!(
                "provider quota spent, parked until {}: {}",
                quota_reset(now).to_rfc3339(),
                parked
                    .iter()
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

/// Whether the run did nothing because of quotas: it landed nothing and every API it planned is
/// parked. Only then does a parked API fail the run (root ADR-0629, addendum 2026-12-03).
pub(crate) fn all_parked<'a>(
    planned: impl IntoIterator<Item = &'a str>,
    parked: &BTreeSet<String>,
    landed: bool,
) -> bool {
    let mut planned = planned.into_iter().peekable();
    !landed && planned.peek().is_some() && planned.all(|api| parked.contains(api))
}
