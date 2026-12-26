//! Files a provider makes every day or every month and gives by the days asked for: a run asks the windows from the day
//! after the last one it asked to yesterday, oldest first. One file may be of several datasets, and lands in each.

use anyhow::Context as _;
use async_trait::async_trait;
use bytes::Bytes;
use chrono::{Days, NaiveDate};
use foundation_publisher_core::provider_outcome;
use serde_json::Value as JsonValue;

use crate::{
    bronze::Bronze,
    data_go_kr::kst_date,
    http::Http,
    run::Failed,
    spec::{WindowRules, Windows},
};

/// One file of an answer.
pub struct Given {
    /// Its name in Bronze: the same file asked twice has the same one.
    pub id: String,
    /// The provider's own name of it.
    pub name: String,
    /// The day it stands for, when that reads as one.
    pub day: Option<NaiveDate>,
    /// What the provider says of it, kept in its ledger row.
    pub said: JsonValue,
    pub bytes: Bytes,
}

/// What gives files by the day.
#[async_trait]
pub trait Feed: Send + Sync {
    /// The files `asked` has of the days `from` to `to`.
    async fn ask(
        &self,
        asked: &Windows,
        from: NaiveDate,
        to: NaiveDate,
        http: &Http,
    ) -> anyhow::Result<Vec<Given>>;

    /// The day the file that landed as `id` stands for.
    fn day_of(&self, id: &str) -> Option<NaiveDate>;
}

/// Asks what each code of `outs` owes and returns what failed, by code. A code stops at the first window that fails, so
/// that none is passed; the others go on, unless the provider refuses the collector itself.
pub async fn walk(
    feed: &dyn Feed,
    rules: &WindowRules,
    http: &Http,
    outs: &mut [(&Windows, Bronze<'_>)],
) -> Failed {
    let mut failed = Vec::new();
    outs.sort_by(|(one, _), (other, _)| one.code.cmp(&other.code));
    for outs in outs.chunk_by_mut(|(one, _), (other, _)| one.code == other.code) {
        let asked = outs[0].0;
        if let Err(error) = every_window(feed, rules, asked, http, outs).await {
            tracing::error!(code = asked.code, error = %format!("{error:#}"), "collection failed");
            let stop = provider_outcome::is_stop(&error);
            failed.push((asked.code.clone(), error));
            if stop {
                break;
            }
        }
    }
    failed
}

async fn every_window(
    feed: &dyn Feed,
    rules: &WindowRules,
    asked: &Windows,
    http: &Http,
    outs: &mut [(&Windows, Bronze<'_>)],
) -> anyhow::Result<()> {
    let at = outs[0].1.at;
    // Today's files are still being made.
    let last = kst_date(at) - Days::new(1);
    let settled = last - Days::new(asked.settles_in_days);
    let mut from = last + Days::new(1);
    for (asked, out) in outs.iter() {
        from = from.min(first_owed(feed, rules, asked, out)?);
    }
    while from <= last {
        let to = (from + Days::new(rules.days.saturating_sub(1))).min(last);
        let files = feed
            .ask(asked, from, to, http)
            .await
            .with_context(|| format!("the days {from} to {to}"))?;
        for (asked, out) in outs.iter_mut() {
            for file in &files {
                out.given(file).await?;
            }
            if !files.is_empty() || to <= settled {
                out.seen
                    .note(&asked_until(asked), &to.to_string(), at)
                    .await?;
            }
        }
        from = to + Days::new(1);
    }
    Ok(())
}

/// The item that keeps the last day asked. A provider asked for another kind of change, or from another first day, is
/// asked from the first day again.
fn asked_until(asked: &Windows) -> String {
    let first = asked.first_day.map(|day| format!("-from-{day}"));
    format!("asked-until-{}{}", asked.change, first.unwrap_or_default())
}

/// The first day `out` was not asked for. Without the note of it, it is told by the newest file Bronze holds: the windows
/// land in order, so only that file's own may be cut short.
fn first_owed(
    feed: &dyn Feed,
    rules: &WindowRules,
    asked: &Windows,
    out: &Bronze<'_>,
) -> anyhow::Result<NaiveDate> {
    if let Some(day) = out.seen.get(&asked_until(asked)) {
        let day: NaiveDate = day
            .parse()
            .with_context(|| format!("asked until {day:?}"))?;
        return Ok(day + Days::new(1));
    }
    if let Some(day) = asked.first_day {
        return Ok(day);
    }
    let newest = out
        .seen
        .items()
        .filter_map(|(item, _, _)| feed.day_of(item))
        .max();
    Ok(newest.map_or(rules.first_day, |day| {
        (day - Days::new(rules.days.saturating_sub(1))).max(rules.first_day)
    }))
}

#[cfg(test)]
mod tests;
