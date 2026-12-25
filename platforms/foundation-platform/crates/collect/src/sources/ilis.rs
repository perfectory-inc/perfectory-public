//! 산업입지정보시스템 (industryland.or.kr): the 산업단지 lists, and the detail of each complex they lack.
//!
//! One request gives a whole list, its rows in another order each time, so a list lands when its rows are not the landed
//! one's. The complexes only the detail knows are those of the V-World profile that the list does not carry.

use std::{
    collections::BTreeSet,
    io::{Cursor, Read, Seek},
};

use anyhow::{bail, ensure, Context as _};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use collection_application::ports::BronzeIngestUnitOfWork;
use foundation_outbox::{
    object_storage::{R2ObjectStorage, R2ObjectStorageConfig},
    ObjectStorageService,
};
use reqwest::header::ACCEPT;
use serde_json::{json, Value as JsonValue};
use sqlx::PgPool;

use crate::{
    bronze::{Bronze, NATIONAL, ONE_PAGE},
    complex_profile::read_profile,
    http::Http,
    seen::Seen,
    source::{Source, Task, Whole},
    spec::{Asked, Dataset, Rows, Spec},
};

/// This source's description.
pub const SOURCE: &str = include_str!("../../../../datasets/sources/ilis/source.yaml");

/// The Bronze source whose complexes must all have a location.
const PROFILE: &str = "vworldkr__industrial_complex_profile";

/// The place of a list row in its answer, which says nothing of the complex.
const PLACE: &str = "rn";

/// How many rows the provider says a list has.
const COUNT: &str = "/result/cnt";

/// The codes `dataset` is asked by: those of the newest profile that the landed list lacks; none for a list.
///
/// # Errors
/// Nothing was received of the list or the profile, one does not read, or the list lacks more than it may.
pub async fn codes(
    pool: &PgPool,
    ledger: &dyn BronzeIngestUnitOfWork,
    storage: &dyn ObjectStorageService,
    spec: &Spec,
    dataset: &Dataset,
    at: DateTime<Utc>,
) -> anyhow::Result<Vec<String>> {
    let Asked::EachLacking { lacked_by, at_most } = &dataset.rows()?.asked else {
        return Ok(Vec::new());
    };
    let list = spec
        .datasets
        .get(lacked_by)
        .context("lacked by no dataset")?;
    let seen = Seen::load(pool, &spec.bronze_source(list)?).await?;
    let landed = Bronze::new(spec, list, seen, ledger, storage, at)
        .landed_answer()
        .await?
        .context("no 산업단지 list was received")?;
    let codes = unlisted(
        &newest_profile(pool).await?,
        &rows(&serde_json::from_slice(&landed)?, &list.rows()?.rows_at)?,
    );
    asked(codes, *at_most)
}

/// The complexes of the newest profile received, read with the lane's read-only key.
async fn newest_profile(pool: &PgPool) -> anyhow::Result<Vec<String>> {
    let key: String = sqlx::query_scalar(
        "SELECT object.object_key
           FROM catalog.bronze_object AS object
           JOIN catalog.source_catalog AS source ON source.id = object.source_catalog_id
          WHERE source.slug = $1 AND object.object_key LIKE '%.zip'
          ORDER BY object.provider_updated_at DESC NULLS LAST, object.collected_at DESC, object.id DESC
          LIMIT 1",
    )
    .bind(PROFILE)
    .fetch_optional(pool)
    .await
    .context("failed to read the newest profile")?
    .with_context(|| format!("nothing was received of {PROFILE}"))?;
    let store = R2ObjectStorage::from_config(R2ObjectStorageConfig::lakehouse_reader_from_env()?);
    let zip = store
        .read_object_bytes(&key)
        .await
        .with_context(|| format!("failed to read {key}"))?;
    profile_codes(Cursor::new(zip)).with_context(|| format!("failed to read {key}"))
}

fn profile_codes(zip: impl Read + Seek) -> anyhow::Result<Vec<String>> {
    let records = read_profile(zip, None, None)?.records;
    Ok(records
        .into_iter()
        .map(|record| record.official_complex_code)
        .collect())
}

/// The codes of `profile` no row of `list` carries, in order, each once.
fn unlisted(profile: &[String], list: &[&JsonValue]) -> Vec<String> {
    let mut known: BTreeSet<&str> = list
        .iter()
        .filter_map(|row| row["danji_cd"].as_str())
        .map(str::trim)
        .collect();
    profile
        .iter()
        .map(|code| code.trim())
        .filter(|code| !code.is_empty() && known.insert(code))
        .map(str::to_owned)
        .collect()
}

/// `codes`, each a path segment of a request.
fn asked(codes: Vec<String>, at_most: usize) -> anyhow::Result<Vec<String>> {
    ensure!(
        codes.len() <= at_most,
        "the list lacks {} complexes of the profile, more than {at_most}: it is no whole list",
        codes.len()
    );
    for code in &codes {
        ensure!(
            code.bytes().all(|byte| byte.is_ascii_alphanumeric()),
            "{code:?} is no complex code"
        );
    }
    Ok(codes)
}

/// The source of `dataset`, asked by `codes` when it is asked one by one.
///
/// # Errors
/// The dataset is not received by its rows.
pub fn of_dataset(dataset: &Dataset, codes: Vec<String>) -> anyhow::Result<Vec<Box<dyn Source>>> {
    let rows = dataset.rows()?.clone();
    Ok(match rows.asked {
        Asked::Once { page_rows } => vec![Box::new(List { rows, page_rows })],
        Asked::EachLacking { .. } => vec![Box::new(Details { rows, codes })],
    })
}

struct List {
    rows: Rows,
    page_rows: u32,
}

#[async_trait]
impl Source for List {
    async fn plan(&self, _held: &Bronze<'_>, _http: &Http) -> anyhow::Result<Vec<Task>> {
        Ok(vec![Task(self.rows.operation.clone())])
    }

    async fn fetch(&self, task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let request = http
            .post(&self.rows.path)
            .json(&json!({"pageNo": 1, "pageSize": self.page_rows}))
            .header(ACCEPT, "application/json");
        let body = http.bytes(&task.0, request).await?;
        let answer = serde_json::from_slice(&body)?;
        let rows = rows(&answer, &self.rows.rows_at)?;
        let received = rows.len() as u64;
        ensure!(
            received > 0 && received < u64::from(self.page_rows),
            "a list of {received} rows, asked for {}, is no whole one",
            self.page_rows
        );
        let announced = answer.pointer(COUNT).and_then(JsonValue::as_u64);
        let whole = Whole::counted(received, announced.unwrap_or(received))?;
        if let Some(landed) = out.landed_answer().await? {
            let landed = serde_json::from_slice(&landed)?;
            if in_any_order(&self::rows(&landed, &self.rows.rows_at)?) == in_any_order(&rows) {
                return Ok(());
            }
        }
        let landed = out
            .answer(NATIONAL, self.page_rows, body, received, whole)
            .await?;
        out.received(ONE_PAGE, &landed).await
    }
}

struct Details {
    rows: Rows,
    codes: Vec<String>,
}

#[async_trait]
impl Source for Details {
    async fn plan(&self, _held: &Bronze<'_>, _http: &Http) -> anyhow::Result<Vec<Task>> {
        Ok(self.codes.iter().cloned().map(Task).collect())
    }

    async fn fetch(&self, task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let code = task.0.as_str();
        let request = http
            .get(&format!("{}/{code}", self.rows.path))
            .header(ACCEPT, "application/json");
        let body = http.bytes(code, request).await?;
        let answer: JsonValue = serde_json::from_slice(&body)?;
        ensure!(
            answer
                .pointer(&self.rows.rows_at)
                .and_then(JsonValue::as_object)
                .is_some_and(|record| !record.is_empty()),
            "the answer has no record at {}",
            self.rows.rows_at
        );
        let landed = out
            .answer(&format!("complex={code}"), 1, body, 1, Whole::body())
            .await?;
        out.received(code, &landed).await
    }
}

/// The rows of a list's answer.
fn rows<'a>(answer: &'a JsonValue, at: &str) -> anyhow::Result<Vec<&'a JsonValue>> {
    match answer.pointer(at) {
        Some(JsonValue::Array(rows)) => Ok(rows.iter().collect()),
        _ => bail!("the answer has no rows at {at}"),
    }
}

/// `rows` without their places, sorted.
fn in_any_order(rows: &[&JsonValue]) -> Vec<String> {
    let mut rows: Vec<String> = rows
        .iter()
        .map(|row| {
            let mut row = (*row).clone();
            if let Some(fields) = row.as_object_mut() {
                fields.remove(PLACE);
            }
            row.to_string()
        })
        .collect();
    rows.sort_unstable();
    rows
}

#[cfg(test)]
mod tests;
