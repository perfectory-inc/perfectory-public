//! 행정표준코드관리시스템 (code.go.kr): the 법정동 전체 표.
//!
//! The table is 58 MB and changes a few times a year, so the site is first asked for the codes made or abolished since a
//! day (70 KB). The answer it gave when the whole table was last read says nothing changed. Any other answer, or another
//! day, reads the whole table, which lands when its rows are not the landed table's: two answers never share their bytes,
//! each carries the time it was made.

use anyhow::{bail, Context as _};
use async_trait::async_trait;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use foundation_publisher_core::legal_dong_table::{CodeRow, FullTableContract};
use reqwest::header::{HeaderMap, COOKIE, REFERER, SET_COOKIE};
use sha2::{Digest as _, Sha256};

use crate::{
    bronze::Bronze,
    http::Http,
    seen::Seen,
    source::{Source, Task, Whole},
    spec::{Changes, Dataset, FileFormat, Mode, Table},
};

/// This source's description.
pub const SOURCE: &str = include_str!("../../../../datasets/sources/code-go-kr/source.yaml");

/// The item that keeps the day last asked from and the digest of its answer, once the whole table was read.
const CONFIRMED: &str = "changes-confirmed";

/// The source of `dataset`.
///
/// # Errors
/// The dataset is no table.
pub fn of_dataset(dataset: &Dataset) -> anyhow::Result<Vec<Box<dyn Source>>> {
    match &dataset.mode {
        Mode::Table(table) => Ok(vec![Box::new(LegalDong(table.clone()))]),
        _ => bail!("{} is no table", dataset.slug),
    }
}

struct LegalDong(Table);

#[async_trait]
impl Source for LegalDong {
    async fn plan(&self, _seen: &Seen, _http: &Http) -> anyhow::Result<Vec<Task>> {
        Ok(vec![Task(self.0.file.clone())])
    }

    async fn fetch(&self, _task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let table = FullTableContract::compiled()?;
        let confirmed = out.seen.get(CONFIRMED);
        let since = asked_from(confirmed, &self.0.changes, out.at);
        let cookies = self.cookies(http).await?;
        let changes = table.parse(text(&self.ask(http, &cookies, Some(since)).await?)?)?;
        let answer = format!("{since} {}", digest(&changes)?);
        if confirmed == Some(answer.as_str()) {
            return Ok(());
        }
        let page = self.ask(http, &cookies, None).await?;
        let rows = table.parse(text(&page)?)?;
        let landed = match out.landed_bytes(&self.0.file, FileFormat::Html).await? {
            Some(page) => Some(table.parse(text(&page)?)?),
            None => None,
        };
        let before = landed.as_ref().map(|rows| rows.len() as u64);
        table.check_table_size(rows.len() as u64, before)?;
        if landed.as_ref() != Some(&rows) {
            out.file(&self.0.file, page, Whole::body()).await?;
        }
        let at = out.at;
        out.seen.note(CONFIRMED, &answer, at).await
    }
}

impl LegalDong {
    /// Opens the form's page for the session its answers need.
    async fn cookies(&self, http: &Http) -> anyhow::Result<String> {
        let page = http.text("the form page", http.get(&self.0.path)).await?;
        Ok(cookies(&page.headers))
    }

    /// Posts the form: for every code, or for those that changed from `since` on.
    async fn ask(
        &self,
        http: &Http,
        cookies: &str,
        since: Option<NaiveDate>,
    ) -> anyhow::Result<Vec<u8>> {
        let (mut form, mut what) = (self.0.form.clone(), "the table");
        if let Some(since) = since {
            let changes = &self.0.changes;
            form.insert(changes.from_field.clone(), since.to_string());
            form.insert(changes.to_field.clone(), changes.to_day.clone());
            what = "the changes";
        }
        let mut request = http
            .post(&self.0.path)
            .header(REFERER, http.url(&self.0.path))
            .form(&form);
        if !cookies.is_empty() {
            request = request.header(COOKIE, cookies);
        }
        http.bytes(what, request).await
    }
}

/// The day the changes are asked from: the one confirmed, for as long as it is kept, or a new one on the site's calendar.
fn asked_from(confirmed: Option<&str>, changes: &Changes, at: DateTime<Utc>) -> NaiveDate {
    let today = (at + Duration::hours(9)).date_naive();
    let new = today - Duration::days(changes.lookback_days.into());
    confirmed
        .and_then(|confirmed| confirmed.split_once(' '))
        .and_then(|(day, _)| day.parse().ok())
        .filter(|day| new - *day < Duration::days(changes.kept_days.into()))
        .unwrap_or(new)
}

fn cookies(headers: &HeaderMap) -> String {
    headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|cookie| cookie.to_str().ok()?.split(';').next())
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("; ")
}

fn digest(rows: &[CodeRow]) -> anyhow::Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(rows)?)))
}

fn text(page: &[u8]) -> anyhow::Result<&str> {
    std::str::from_utf8(page).context("the page is not UTF-8")
}

#[cfg(test)]
mod tests;
