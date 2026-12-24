//! Which months of the real transactions a run owes, and in what order.
//!
//! The recent months first (age 0-2, asked again daily), then the older refresh tiers (3-12 weekly,
//! 13-24 monthly: cancellations arrive up to 442 days after a contract), then the history never asked:
//! first the newest `recent_history_months` of every dataset, newest month first across them all, then
//! the older rest by priority, each newest month first.

use std::collections::BTreeMap;

use anyhow::ensure;
use chrono::{DateTime, Datelike, Utc};
use serde::{Deserialize, Serialize};

use crate::data_go_kr_onbid_collect::kst_date;

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Tier {
    pub(crate) max_age_months: u32,
    pub(crate) every_days: i64,
}

/// Which months the collector owes and in what order.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct MonthPlan {
    pub(crate) refresh_tiers: Vec<Tier>,
    /// How many whole months before the current one every dataset fills first, month by month
    /// across them all, before the older history goes by `priority`.
    /// `rt-molit-real-transaction.contract.json` names it, for the served coverage reads it too.
    #[serde(skip)]
    pub(crate) recent_history_months: u32,
    pub(crate) priority: Vec<String>,
}

impl MonthPlan {
    fn priority_of(&self, name: &str) -> usize {
        self.priority
            .iter()
            .position(|p| p == name)
            .unwrap_or(self.priority.len())
    }

    fn tier_of(&self, age: i32) -> Option<usize> {
        let age = u32::try_from(age).unwrap_or(0);
        self.refresh_tiers
            .iter()
            .position(|tier| age <= tier.max_age_months)
    }

    /// # Errors
    /// When the tiers do not grow in age.
    pub(crate) fn check(&self) -> anyhow::Result<()> {
        ensure!(
            self.refresh_tiers
                .windows(2)
                .all(|w| w[0].max_age_months < w[1].max_age_months),
            "refresh_tiers must grow in max_age_months"
        );
        Ok(())
    }
}

/// A calendar month as `year * 12 + (month - 1)`.
pub(crate) type Month = i32;

/// `YYYY-MM` or `YYYYMM` as a [`Month`].
///
/// # Errors
/// When the text is not a month.
pub(crate) fn month_index(text: &str) -> anyhow::Result<Month> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    ensure!(digits.len() == 6, "not a YYYY-MM month: {text:?}");
    let year: i32 = digits[..4].parse()?;
    let month: i32 = digits[4..].parse()?;
    ensure!((1..=12).contains(&month), "not a month: {text:?}");
    Ok(year * 12 + month - 1)
}

#[must_use]
pub(crate) fn yyyymm(month: Month) -> String {
    format!("{:04}{:02}", month.div_euclid(12), month.rem_euclid(12) + 1)
}

fn kst_month(at: DateTime<Utc>) -> Month {
    let date = kst_date(at);
    date.year() * 12 + i32::try_from(date.month0()).unwrap_or(0)
}

/// One (dataset, month): when it was last read whole, and the checksum of that object.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct MonthMark {
    pub(crate) completed_utc: Option<DateTime<Utc>>,
    pub(crate) checksum_sha256: Option<String>,
    pub(crate) provider_count: Option<u64>,
    /// Every row the provider counted arrived. A month stored without that check is owed again at once.
    #[serde(default)]
    pub(crate) verified: bool,
    /// The digest of the 시군구 the month was asked for: a month asked for another list, or before the list was recorded, is owed again at once.
    #[serde(default)]
    pub(crate) districts_sha256: Option<String>,
}

#[must_use]
pub(crate) fn month_key(dataset: &str, month: Month) -> String {
    format!("{dataset}/{}", yyyymm(month))
}

/// Why a month is owed, in the order a run asks them.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
pub(crate) enum Stage {
    /// A month of the first refresh tier (age 0-2), asked again daily.
    Recent,
    /// A month stored unchecked, or asked for other 시군구 than a month is asked for now: asked again at once, whatever its age, so a clean copy
    /// lands beside the earlier one.
    Recheck,
    /// A later refresh tier (`tier` is its index in the contract).
    Refresh { tier: usize },
    /// A month never read whole within `recent_history_months` of the current one: every dataset's,
    /// newest month first across them all (`newest_first` is the negated month), so each fills its
    /// recent years before any dataset's older ones.
    RecentHistory { newest_first: Month },
    /// A month never read whole, older than that: the history.
    Backfill,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct WorkItem {
    pub(crate) stage: Stage,
    pub(crate) priority: usize,
    /// Newest month first: the negated month index.
    pub(crate) newest_first: Month,
    pub(crate) dataset: String,
    pub(crate) month: Month,
}

/// Every month owed now of the datasets `first_months` names (each from its first month), given the
/// marks of the months read so far, in asking order. `districts` is the digest of the 시군구 a month is
/// asked for now (`MonthMark::districts_sha256`).
///
/// # Errors
/// When a dataset's first month does not parse.
pub(crate) fn plan_months<'a>(
    plan: &MonthPlan,
    first_months: impl IntoIterator<Item = (&'a str, &'a str)>,
    months: &BTreeMap<String, MonthMark>,
    districts: &str,
    now: DateTime<Utc>,
) -> anyhow::Result<Vec<WorkItem>> {
    let current = kst_month(now);
    let mut work = Vec::new();
    for (name, first_month) in first_months {
        for month in month_index(first_month)?..=current {
            let mark = months.get(&month_key(name, month));
            let completed = mark.and_then(|mark| mark.completed_utc);
            let tier = plan.tier_of(current - month);
            let unchecked = completed.is_some()
                && !mark.is_some_and(|mark| {
                    mark.verified && mark.districts_sha256.as_deref() == Some(districts)
                });
            let recent_history =
                u32::try_from(current - month).is_ok_and(|age| age <= plan.recent_history_months);
            let stage = match (completed, tier) {
                _ if unchecked => Stage::Recheck,
                (None, Some(0)) => Stage::Recent,
                (None, _) if recent_history => Stage::RecentHistory {
                    newest_first: -month,
                },
                (None, _) => Stage::Backfill,
                (Some(at), Some(tier)) => {
                    if now - at < chrono::Duration::days(plan.refresh_tiers[tier].every_days) {
                        continue;
                    }
                    if tier == 0 {
                        Stage::Recent
                    } else {
                        Stage::Refresh { tier }
                    }
                }
                (Some(_), None) => continue,
            };
            work.push(WorkItem {
                stage,
                priority: plan.priority_of(name),
                newest_first: -month,
                dataset: name.to_owned(),
                month,
            });
        }
    }
    work.sort();
    Ok(work)
}

#[cfg(test)]
mod tests;
