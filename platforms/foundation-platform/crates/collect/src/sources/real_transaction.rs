//! 국토교통부 실거래가, 12 kinds, each an open API of the portal: one 계약 달 of the whole country is an edition.
//!
//! Every 시군구 of the month is asked to its last page, and the month lands when all of them answered. A young month is
//! asked again, for a deal is reported within 30 days and cancelled up to 442 days after its contract. When the 시군구 of
//! today are not the ones a month holds, only those it lacks are asked, and it lands with the answers it held for the others:
//! an object is always the whole month, for the Silver load takes what the newest one leaves out as withdrawn.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Context as _};
use async_trait::async_trait;
use chrono::{Datelike as _, NaiveDate};
use foundation_shared_kernel::settings;
use serde::Deserialize;

use crate::{
    bronze::Bronze,
    data_go_kr::{kst_date, OpenApi, ResultCodes},
    http::Http,
    source::{Source, Task, Whole},
    sources::code_go_kr::Regions,
    spec::{Dataset, Mode, MonthRules, Spec},
};

/// This source's description.
pub const SOURCE: &str =
    include_str!("../../../../datasets/sources/real-transaction-open-api/source.yaml");

/// What the Silver load and the served coverage read of the same twelve datasets.
const DATASETS: &str =
    include_str!("../../../../datasets/sources/rt-molit/rt-molit-real-transaction.contract.json");

/// The item that keeps which 시군구 a month holds.
fn sigungu_of(month: &str) -> String {
    format!("sigungu/{month}")
}

/// The item that keeps the day a month was last asked and answered what it holds already.
fn same_of(month: &str) -> String {
    format!("same/{month}")
}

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

    /// Whether every 시군구 of `month` is asked today: it was never read, or it is young and its turn has come.
    fn owed(&self, month: Month, held: &Bronze<'_>) -> bool {
        let Some(read) = held.received_at(&month.name()) else {
            return true;
        };
        let read = read.max(held.seen.when(&same_of(&month.name())).unwrap_or(read));
        // By the calendar: a day's run starts a few minutes before the last one's hour as often as after it.
        let today = kst_date(held.at);
        let days = (today - kst_date(read)).num_days();
        let age = Month::of(today).0 - month.0;
        let rule = self
            .rules
            .asked_again
            .iter()
            .find(|rule| age <= rule.up_to_months);
        rule.is_some_and(|rule| days >= rule.every_days)
    }

    /// The answers of `month` that still stand, by 시군구, and whether the month is whole with them. Where a 시군구 left the
    /// list its deals are now told under others of its 시도, so none of that 시도 stand.
    async fn standing(
        &self,
        month: &str,
        held: &Bronze<'_>,
    ) -> anyhow::Result<(BTreeMap<String, Vec<String>>, bool)> {
        let mut answers: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for line in held.month_lines(month).await?.unwrap_or_default() {
            let asked: Asked = serde_json::from_str(&line).context("a landed answer")?;
            let of = answers.entry(asked.request.sigungu).or_default();
            of.push(line);
        }
        let today: BTreeSet<&String> = self.regions.sigungu.iter().collect();
        let changed: BTreeSet<String> = answers
            .keys()
            .filter(|code| !today.contains(code))
            .map(|code| sido(code).to_owned())
            .collect();
        answers.retain(|code, _| today.contains(code) && !changed.contains(sido(code)));
        let whole = changed.is_empty() && answers.len() == today.len();
        Ok((answers, whole))
    }
}

/// A 시군구 code's 시도.
fn sido(code: &str) -> &str {
    code.get(..2).unwrap_or(code)
}

/// Whether two readings of a month differ in nothing but when they were asked.
fn say_the_same(held: &[String], read: &[String]) -> bool {
    let answer = |line: &str| -> Option<serde_json::Value> {
        let mut answer: serde_json::Value = serde_json::from_str(line).ok()?;
        answer.as_object_mut()?.remove("requested_at_utc")?;
        Some(answer)
    };
    held.len() == read.len()
        && held.iter().zip(read).all(|(held, read)| {
            let held = answer(held);
            held.is_some() && held == answer(read)
        })
}

/// What a landed line says it was asked.
#[derive(Deserialize)]
struct Asked {
    request: AskedFor,
}

#[derive(Deserialize)]
struct AskedFor {
    #[serde(rename = "LAWD_CD")]
    sigungu: String,
}

#[async_trait]
impl Source for Kind {
    /// The newest month first.
    async fn plan(&self, held: &Bronze<'_>, _http: &Http) -> anyhow::Result<Vec<Task>> {
        let sigungu = self.regions.digest();
        Ok((self.first.0..=Month::of(kst_date(held.at)).0)
            .rev()
            .map(Month)
            .filter(|month| {
                self.owed(*month, held)
                    || held.seen.get(&sigungu_of(&month.name())) != Some(sigungu.as_str())
            })
            .map(|month| Task(month.name()))
            .collect())
    }

    async fn fetch(&self, task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let (mut standing, whole) = if self.owed(Month::named(&task.0)?, out) {
            (BTreeMap::new(), false)
        } else {
            self.standing(&task.0, out).await?
        };
        if !whole {
            let every = standing.is_empty();
            let (mut lines, mut read) = (Vec::new(), Vec::new());
            for sigungu in &self.regions.sigungu {
                if let Some(answers) = standing.remove(sigungu) {
                    lines.extend(answers);
                    continue;
                }
                let asked = [("LAWD_CD", sigungu.clone()), ("DEAL_YMD", task.0.clone())];
                let pages = self
                    .api
                    .pages(&asked, self.rules.page_rows, out.at, http, &mut lines);
                read.push(pages.await?);
            }
            // The few 시군구 new to the list say nothing of a month the others hold.
            let read = if every {
                Whole::of(out.dataset, read)?
            } else {
                Whole::body()
            };
            let running = Month::named(&task.0)?.0 == Month::of(kst_date(out.at)).0;
            if running && read.rows() == Some(0) && !out.holds(&task.0) {
                // A month's first days, before anybody told a deal of it: it is asked again tomorrow.
                return Ok(());
            }
            // Each 시군구's pages held the count the provider gave, this time or when they landed.
            // One that does not read back lands again: the answers in hand cost more than the comparison saves.
            let held = out.month_lines(&task.0).await.unwrap_or_else(|error| {
                tracing::warn!(error = %format!("{error:#}"), "the held month does not read back");
                None
            });
            if held.is_some_and(|held| say_the_same(&held, &lines)) {
                let (day, at) = (kst_date(out.at).to_string(), out.at);
                out.seen.note(&same_of(&task.0), &day, at).await?;
            } else {
                out.month(&task.0, &lines, read).await?;
            }
        }
        let at = out.at;
        out.seen
            .note(&sigungu_of(&task.0), &self.regions.digest(), at)
            .await
    }
}

/// A calendar month, counted from the year 0.
#[derive(Clone, Copy)]
struct Month(i32);

impl Month {
    fn of(day: NaiveDate) -> Self {
        Self(day.year() * 12 + day.month0().cast_signed())
    }

    /// The month [`Self::name`] names.
    fn named(name: &str) -> anyhow::Result<Self> {
        let day = NaiveDate::parse_from_str(&format!("{name}01"), "%Y%m%d");
        day.map(Self::of)
            .with_context(|| format!("no month {name}"))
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
