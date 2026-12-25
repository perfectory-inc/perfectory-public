//! The site's two lists: the properties in progress, and the results of the last days' sales.

use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use tokio::time::Instant;

use super::asking::{Answer, Asking, Question};

/// What is asked of one list.
#[derive(Clone, Debug, Deserialize)]
pub struct Search {
    pub dataset_slug: String,
    pub operation: String,
    path: String,
    page_size: u64,
    pace_group: String,
    headers: BTreeMap<String, String>,
    pub(super) conditions: Vec<BTreeMap<String, String>>,
    /// The sale dates every request of the list names.
    #[serde(default)]
    date_window: Option<DateWindow>,
}

/// The days around the run's own.
#[derive(Clone, Debug, Deserialize)]
struct DateWindow {
    start_field: String,
    end_field: String,
    days_before: i64,
    days_after: i64,
}

/// A list as one run read it.
#[derive(Debug, Default, Serialize)]
pub struct List {
    #[serde(skip)]
    pub lines: Vec<String>,
    /// Every condition was read to its last page.
    pub whole: bool,
    pub rows: u64,
    /// The pages that were not read, and why.
    pub failed: Vec<String>,
}

impl List {
    /// Adds one page and returns its rows and how many the condition has; none when it was not read.
    fn page(&mut self, what: &str, answer: Option<Answer>) -> Option<(u64, u64)> {
        let Some(answer) = answer else {
            self.failed.push(format!("{what}: the run's time ran out"));
            return None;
        };
        let total = match &answer.data()["dma_pageInfo"]["totalCnt"] {
            JsonValue::String(text) => text.trim().parse().ok(),
            JsonValue::Number(number) => number.as_u64(),
            _ => None,
        };
        let rows = answer.rows("/data/dlt_srchResult").len() as u64;
        let (body, why) = match answer.read {
            Ok((_, body)) => (Some(body), "the answer says no total".to_owned()),
            Err((why, body)) => (body, why),
        };
        if let Some(body) = body {
            let mut line = answer.line;
            line["body"] = json!(body);
            self.lines.push(line.to_string());
        }
        let Some(total) = total else {
            self.failed.push(format!("{what}: {why}"));
            return None;
        };
        self.rows += rows;
        Some((rows, total))
    }
}

impl Search {
    /// What a request for page `number` under `condition` says, on the run's `today`.
    pub(super) fn body(
        &self,
        condition: &BTreeMap<String, String>,
        number: u64,
        today: NaiveDate,
    ) -> JsonValue {
        let mut condition = condition.clone();
        if let Some(window) = &self.date_window {
            let day = |days| (today + Duration::days(days)).format("%Y%m%d").to_string();
            condition.insert(window.start_field.clone(), day(-window.days_before));
            condition.insert(window.end_field.clone(), day(window.days_after));
        }
        json!({
            "dma_pageInfo": {"pageNo": number, "pageSize": self.page_size, "totalYn": "Y"},
            "dma_srchGdsDtlSrchInfo": condition,
        })
    }
}

/// Reads `search`: for each condition its first page, which tells how many there are, then the others together.
///
/// # Errors
/// `source.yaml` has no such pace group.
pub async fn read(
    search: &Search,
    asking: &Asking<'_>,
    today: NaiveDate,
    until: Instant,
) -> anyhow::Result<List> {
    let mut list = List::default();
    for (n, condition) in search.conditions.iter().enumerate() {
        let question = |number| Question {
            operation: &search.operation,
            path: &search.path,
            headers: &search.headers,
            pace_group: &search.pace_group,
            body: search.body(condition, number, today),
            print: None,
        };
        let named = |number: u64| format!("condition {n} page {number}");
        let first = asking.ask(question(1), until).await?;
        let Some((rows, total)) = list.page(&named(1), first) else {
            continue;
        };
        if rows == 0 || rows >= total {
            continue;
        }
        let pages = total.div_ceil(search.page_size.max(1));
        let questions: Vec<_> = (2..=pages).map(question).collect();
        // The gate of the pace group says how many are asked together.
        let at_once = questions.len();
        let answers = asking.all(questions, at_once, until).await?;
        for (number, answer) in (2..=pages).zip(answers) {
            list.page(&named(number), answer);
        }
    }
    list.whole = list.failed.is_empty();
    Ok(list)
}
