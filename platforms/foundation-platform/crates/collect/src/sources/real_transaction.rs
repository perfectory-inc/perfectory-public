//! 국토교통부 실거래가, 12 kinds, each an open API of the portal: one 계약 달 of the whole country is an edition.
//!
//! Every 시군구 of the month is asked to its last page, and the month lands when all of them answered. A young month is
//! asked again, for a deal is reported within 30 days and cancelled up to 442 days after its contract; an older one only
//! when the 시군구 it was asked for are not today's.

use std::collections::BTreeMap;

use anyhow::{bail, Context as _};
use async_trait::async_trait;
use chrono::{DateTime, Datelike as _, NaiveDate, Utc};
use foundation_shared_kernel::settings;
use serde::Deserialize;

use crate::{
    bronze::Bronze,
    data_go_kr::{kst_date, OpenApi, ResultCodes},
    http::Http,
    source::{Source, Task},
    sources::code_go_kr::Regions,
    spec::{Dataset, Mode, MonthRules, Spec},
};

/// This source's description.
pub const SOURCE: &str =
    include_str!("../../../../datasets/sources/real-transaction-open-api/source.yaml");

/// What the Silver load and the served coverage read of the same twelve datasets.
const DATASETS: &str =
    include_str!("../../../../datasets/sources/rt-molit/rt-molit-real-transaction.contract.json");

/// The item that keeps which 시군구 a month is asked for, since when.
const SIGUNGU: &str = "sigungu";

/// The first month the provider holds of each dataset.
#[derive(Deserialize)]
struct FirstMonths {
    datasets: BTreeMap<String, FirstMonth>,
}

#[derive(Deserialize)]
struct FirstMonth {
    first_month: String,
}

/// The source of `dataset`, asked with the portal's key.
///
/// # Errors
/// The dataset is not asked by month, its first month is not known, or the key is not set.
pub fn of_dataset(
    spec: &Spec,
    dataset: &Dataset,
    regions: &Regions,
) -> anyhow::Result<Vec<Box<dyn Source>>> {
    let key = settings::required("DATA_GO_KR_SERVICE_KEY")?;
    Ok(vec![Box::new(Kind::of(spec, dataset, regions, &key)?)])
}

struct Kind {
    api: OpenApi,
    rules: MonthRules,
    first: Month,
    regions: Regions,
}

impl Kind {
    fn of(spec: &Spec, dataset: &Dataset, regions: &Regions, key: &str) -> anyhow::Result<Self> {
        let Mode::Months(months) = &dataset.mode else {
            bail!("{} is not asked by month", dataset.slug);
        };
        let first: FirstMonths = serde_json::from_str(DATASETS)?;
        let first = first
            .datasets
            .get(&dataset.slug)
            .with_context(|| format!("no first month is known of {}", dataset.slug))?;
        let codes = ResultCodes {
            ok: "000".to_owned(),
            no_data: "03".to_owned(),
        };
        Ok(Self {
            api: OpenApi::new(
                &months.path,
                codes,
                key.trim().to_owned(),
                [("_type", "json".to_owned())],
            ),
            rules: spec
                .months
                .clone()
                .context("source.yaml says no rules of a month")?,
            first: Month::of(format!("{}-01", first.first_month).parse()?),
            regions: regions.clone(),
        })
    }

    /// Whether a month of `age` that was read at `read` is owed again today.
    fn again(&self, age: i32, read: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        // By the calendar: a day's run starts a few minutes before the last one's hour as often as after it.
        let days = (kst_date(now) - kst_date(read)).num_days();
        let rule = self
            .rules
            .asked_again
            .iter()
            .find(|rule| age <= rule.up_to_months);
        rule.is_some_and(|rule| days >= rule.every_days)
    }
}

#[async_trait]
impl Source for Kind {
    /// The newest month first.
    async fn plan(&self, held: &Bronze<'_>, _http: &Http) -> anyhow::Result<Vec<Task>> {
        let same_regions = held.seen.get(SIGUNGU) == Some(self.regions.digest().as_str());
        let since = held
            .seen
            .when(SIGUNGU)
            .filter(|_| same_regions)
            .unwrap_or(held.at);
        let today = Month::of(kst_date(held.at));
        Ok((self.first.0..=today.0)
            .rev()
            .map(|month| (today.0 - month, Month(month).name()))
            .filter(|(age, month)| {
                held.received_at(month)
                    .is_none_or(|read| read < since || self.again(*age, read, held.at))
            })
            .map(|(_, month)| Task(month))
            .collect())
    }

    async fn fetch(&self, task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let (mut lines, mut whole) = (Vec::new(), None);
        for sigungu in &self.regions.sigungu {
            let asked = [("LAWD_CD", sigungu.clone()), ("DEAL_YMD", task.0.clone())];
            whole = Some(
                self.api
                    .pages(&asked, self.rules.page_rows, out.at, http, &mut lines)
                    .await?,
            );
        }
        let whole = whole.context("there is no 시군구 to ask for")?;
        out.month(&task.0, &lines, whole).await?;
        let at = out.at;
        out.seen.note(SIGUNGU, &self.regions.digest(), at).await
    }
}

/// A calendar month, counted from the year 0.
#[derive(Clone, Copy)]
struct Month(i32);

impl Month {
    fn of(day: NaiveDate) -> Self {
        Self(day.year() * 12 + day.month0().cast_signed())
    }

    /// `YYYYMM`.
    fn name(self) -> String {
        format!(
            "{:04}{:02}",
            self.0.div_euclid(12),
            self.0.rem_euclid(12) + 1
        )
    }
}

#[cfg(test)]
mod tests;
