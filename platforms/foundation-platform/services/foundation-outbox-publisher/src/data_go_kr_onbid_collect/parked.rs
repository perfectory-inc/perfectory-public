//! A data.go.kr API parked until its quota resets: when it may be
//! asked again, what the run records and warns of, and when parking fails the run.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use collect::data_go_kr::quota_reset;
use outbound_http_infrastructure::{unreachable_warning, RateEvidence};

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
/// parked for the day. Only then does parking end the run.
pub(crate) fn all_parked<'a>(
    planned: impl IntoIterator<Item = &'a str>,
    day: &BTreeSet<String>,
    landed: bool,
) -> bool {
    let mut planned = planned.into_iter().peekable();
    !landed && planned.peek().is_some() && planned.all(|api| day.contains(api))
}
