//! 산업입지정보시스템 (industryland.or.kr): the 산업단지 lists, and the detail of each complex they lack.
//!
//! One request gives a whole list, its rows in another order each time, so a list lands when its rows are not the landed
//! one's. The complexes only the detail knows are those of the V-World profile that the list does not carry.
//!
//! The 고시 and the 분양공고 are boards: a whole list in one answer, and a detail a post, which names its files. A 고시 is not
//! changed after it is made: another one is.

use std::{
    cmp::Reverse,
    collections::BTreeSet,
    io::{Cursor, Read, Seek},
};

use anyhow::{anyhow, bail, ensure, Context as _};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use collection_application::ports::BronzeIngestUnitOfWork;
use foundation_outbox::{
    object_storage::{R2ObjectStorage, R2ObjectStorageConfig},
    ObjectStorageService,
};
use reqwest::{header::ACCEPT, StatusCode, Url};
use serde_json::{json, Value as JsonValue};
use sqlx::PgPool;

use crate::{
    bronze::{Bronze, NATIONAL, ONE_PAGE},
    complex_profile::read_profile,
    http::{gone, refused, Http},
    mode::posts::{envelope, text, Board, File, Listed, Page, Post, Read as ReadPost},
    seen::Seen,
    source::{Source, Task, Whole},
    spec::{Asked, Dataset, Posts, Rows, Spec},
};

/// This source's description.
pub const SOURCE: &str = include_str!("../../../../datasets/sources/ilis/source.yaml");

/// The Bronze source whose complexes must all have a location.
const PROFILE: &str = "vworldkr__industrial_complex_profile";

/// The place of a list row in its answer, which says nothing of the complex.
const PLACE: &str = "rn";

/// Where a file is, by the two names its post gives it.
const FILES: &str = "/cmm/file/download";

/// The files a post names.
const POST_FILES: &str = "saveFiles";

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

/// The board of `dataset`.
///
/// # Errors
/// It is none.
pub fn board(dataset: &Dataset, _: DateTime<Utc>) -> anyhow::Result<Box<dyn Board>> {
    let posts = dataset.posts()?.clone();
    Ok(match dataset.slug.as_str() {
        "industrial_complex_notice_detail" => Box::new(Notices(posts)),
        _ => Box::new(Sales(posts)),
    })
}

/// The 분양공고, which the provider takes down: its list is kept.
struct Sales(Posts);

#[async_trait]
impl Board for Sales {
    async fn page(&self, _number: u32, http: &Http) -> anyhow::Result<Page> {
        listed(&self.0, "par_seq", http).await
    }

    async fn post(&self, listed: &Listed, http: &Http) -> anyhow::Result<Post> {
        let body = match post(&self.0, listed, http).await? {
            Ok(body) => body,
            Err(status) => return Ok(Post::Gone(status.as_u16())),
        };
        if !body["result"].is_object() {
            // A post taken down answers HTTP 200 with `code` 400 and no result.
            let code = whole(&body["code"]).and_then(|code| u16::try_from(code).ok());
            let status = code.and_then(|code| StatusCode::from_u16(code).ok());
            return match status {
                Some(status) if gone(status) => Ok(Post::Gone(status.as_u16())),
                Some(status) if refused(status) => {
                    Err(http.refuse(format!("a post answered code {status}")))
                }
                _ => bail!("no object at /result"),
            };
        }
        let files = named(&body).iter().map(|file| File {
            withdrawn: withdrawn(file),
            ..File::named(
                text(file, "file_name"),
                text(file, "real_file_name"),
                whole(&file["file_size"]),
                address(file, http),
            )
        });
        Ok(Post::Found {
            files: files.collect(),
            body,
        })
    }

    fn line(&self, read: ReadPost<'_>) -> JsonValue {
        envelope("ilis", read)
    }
}

/// The 산업단지 고시, whose lines say of each file what became of it in its own place.
struct Notices(Posts);

#[async_trait]
impl Board for Notices {
    async fn page(&self, _number: u32, http: &Http) -> anyhow::Result<Page> {
        listed(&self.0, "ref_seq", http).await
    }

    async fn post(&self, listed: &Listed, http: &Http) -> anyhow::Result<Post> {
        let body = post(&self.0, listed, http)
            .await?
            .map_err(|status| anyhow!("the post answered HTTP {status}"))?;
        if !body["result"].is_object() {
            let why = "no object at /result".to_owned();
            return Ok(Post::Unread { body, why });
        }
        let files = named(&body).iter().map(|file| File {
            said: file.clone(),
            url: address(file, http),
            withdrawn: withdrawn(file),
        });
        Ok(Post::Found {
            files: files.collect(),
            body,
        })
    }

    fn line(&self, read: ReadPost<'_>) -> JsonValue {
        let mut body = read.body;
        if !read.files.is_empty() {
            body["result"][POST_FILES] = read.files.into();
        }
        json!({
            "notice_sequence": read.listed.id.parse::<i64>().ok(),
            "requested_at_utc": read.requested_at.to_rfc3339(),
            "http_status": read.status,
            "read_outcome": read.outcome.name(),
            "error": read.error,
            "body": body,
        })
    }
}

/// The whole list of a board, the newest (the greatest `id`) first.
async fn listed(posts: &Posts, id: &str, http: &Http) -> anyhow::Result<Page> {
    let served = list(&posts.list, posts.page_rows, http).await?;
    let served = String::from_utf8(served).context("the list is no text")?;
    let answer = json_of("the list", &served, http)?;
    let rows = rows(&answer, "/result/dataList")?;
    ensure!(
        rows.len() < posts.page_rows as usize,
        "a list of {} posts, asked for {}, is no whole one",
        rows.len(),
        posts.page_rows
    );
    let mut numbered: Vec<_> = rows
        .into_iter()
        .filter_map(|row| Some((whole(&row[id])?, row)))
        .collect();
    numbered.sort_by_key(|(id, _)| Reverse(*id));
    let rows = numbered.into_iter().map(|(id, row)| Listed {
        id: id.to_string(),
        row: row.clone(),
    });
    Ok(Page {
        rows: rows.collect(),
        total: answer.pointer(COUNT).and_then(JsonValue::as_u64),
        last: true,
        served: Some(served),
    })
}

async fn post(
    posts: &Posts,
    listed: &Listed,
    http: &Http,
) -> anyhow::Result<Result<JsonValue, StatusCode>> {
    let request = http
        .get(&format!("{}/{}", posts.post, listed.id))
        .header(ACCEPT, "application/json");
    match http.text_or_gone("a post", request).await? {
        Ok(answer) => json_of("a post", &answer.body, http).map(Ok),
        Err(status) => Ok(Err(status)),
    }
}

fn json_of(what: &str, answer: &str, http: &Http) -> anyhow::Result<JsonValue> {
    let read = serde_json::from_str(answer).with_context(|| format!("{what} is no JSON"));
    http.read_of(what, answer, read)
}

fn named(body: &JsonValue) -> &[JsonValue] {
    let files = body["result"][POST_FILES].as_array();
    files.map_or(&[], Vec::as_slice)
}

fn withdrawn(file: &JsonValue) -> bool {
    file["use_yn"] != "Y"
}

fn address(file: &JsonValue, http: &Http) -> Option<String> {
    let names = ["real_file_name", "file_path"];
    let query = names.map(|name| text(file, name).map(|value| (name, value)));
    let query: Option<Vec<_>> = query.into_iter().collect();
    let url = Url::parse_with_params(&http.url(FILES), query?).ok()?;
    Some(url.into())
}

/// A whole number, written as one or as text.
fn whole(value: &JsonValue) -> Option<i64> {
    let text = || value.as_str()?.trim().parse().ok();
    value.as_i64().or_else(text)
}

/// The answer of the list at `path`, asked for `page_rows` rows of it: more than there are.
async fn list(path: &str, page_rows: u32, http: &Http) -> anyhow::Result<Vec<u8>> {
    let request = http
        .post(path)
        .json(&json!({"pageNo": 1, "pageSize": page_rows}))
        .header(ACCEPT, "application/json");
    http.bytes("the list", request).await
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

    async fn fetch(&self, _task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let body = list(&self.rows.path, self.page_rows, http).await?;
        let answer = serde_json::from_slice(&body)?;
        let rows = rows(&answer, &self.rows.rows_at)?;
        let received = rows.len() as u64;
        ensure!(
            received < u64::from(self.page_rows),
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
