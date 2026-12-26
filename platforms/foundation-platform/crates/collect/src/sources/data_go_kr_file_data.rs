//! 공공데이터포털 파일데이터, and the keyless download its 표준데이터 pages offer.
//!
//! A dataset's page names the edition shown now in a hidden input; every edition has a key of its own
//! (`publicDataDetailPk`), its metadata names its file (`atchFileId`), and the file is fetched by that id. The page is
//! read on every run: a key kept from a page went on answering the edition it was copied from (2026-12-22). A
//! 표준데이터 page's own script asks the column list for the current table and then its rows, page by page.

use std::time::Duration;

use anyhow::{bail, ensure, Context as _};
use async_trait::async_trait;
use chrono::{NaiveDate, Utc};
use scraper::Html;
use serde_json::{json, Value as JsonValue};

use crate::{
    html::selector,
    http::{Answer, Http},
    mode::{
        files::{Current, Earlier, Edition, Listed, Shelf},
        pages::{Book, Pass},
    },
    source::Source,
    spec::{Dataset, Mode},
};

/// This source's description.
pub const SOURCE: &str =
    include_str!("../../../../datasets/sources/data-go-kr-file-data/source.yaml");

const METADATA: &str = "/tcs/dss/selectFileDataDownload.do";
const DOWNLOAD: &str = "/cmm/cmm/fileDownload.do";
const EARLIER: &str = "/tcs/dss/selectHistAndCsvData.do";
const COLUMNS: &str = "/download/columList.json";
const ROWS: &str = "/download/standard.json";

/// The sources of `dataset`: its current edition and then its earlier ones, or its pass.
///
/// # Errors
/// The dataset has a mode this source does not serve.
pub fn of_dataset(dataset: &Dataset) -> anyhow::Result<Vec<Box<dyn Source>>> {
    Ok(match &dataset.mode {
        Mode::Files(files) => {
            let shelf = Portal {
                pk: files.pk.clone(),
                download_timeout: files.request_timeout_seconds.map(Duration::from_secs),
            };
            let mut sources: Vec<Box<dyn Source>> = vec![Box::new(Current {
                shelf: shelf.clone(),
                format: files.format,
                year_in_title: files.year_in_title,
            })];
            if let Some(per_run) = files.past_per_run {
                sources.push(Box::new(Earlier {
                    shelf,
                    per_run,
                    year_in_title: files.year_in_title,
                }));
            }
            sources
        }
        Mode::Pages(pages) => vec![Box::new(Pass {
            book: StandardData {
                pk: pages.pk.clone(),
                operation: dataset.operation(),
            },
            max_pages: pages.max_pages,
        })],
        _ => bail!("{} is no file data", dataset.slug),
    })
}

/// The editions of one 파일데이터.
#[derive(Clone)]
struct Portal {
    pk: String,
    download_timeout: Option<Duration>,
}

#[async_trait]
impl Shelf for Portal {
    async fn current(&self, http: &Http) -> anyhow::Result<Listed> {
        let page = http
            .text(
                "the dataset page",
                http.get(&format!("/data/{}/fileData.do", self.pk)),
            )
            .await?;
        read_current(&page.body)
    }

    async fn earlier(&self, current: &Listed, http: &Http) -> anyhow::Result<Vec<Listed>> {
        let form = [
            ("publicDataPk", &self.pk),
            ("publicDataDetailPk", &current.key),
        ];
        let list = http
            .text(
                "the list of earlier editions",
                http.post(EARLIER).form(&form),
            )
            .await?;
        read_earlier(&list.body)
    }

    async fn edition(&self, key: &str, http: &Http) -> anyhow::Result<Edition> {
        let query = [
            ("recommendDataYn", "Y"),
            ("publicDataPk", self.pk.as_str()),
            ("fileDetailSn", "1"),
            ("publicDataDetailPk", key),
        ];
        let answer = http
            .text("the file metadata", http.get(METADATA).query(&query))
            .await?;
        read_edition(&answer.body)
    }

    async fn download(&self, file: &str, http: &Http) -> anyhow::Result<Vec<u8>> {
        let query = [
            ("fileDetailSn", "1"),
            ("insertDataPrcus", "N"),
            ("atchFileId", file),
        ];
        let mut request = http.get(DOWNLOAD).query(&query);
        if let Some(timeout) = self.download_timeout {
            request = request.timeout(timeout);
        }
        http.bytes("the file download", request).await
    }
}

/// The edition a dataset page shows. A page without its key (a notice, a changed page) or its title is refused.
fn read_current(page: &str) -> anyhow::Result<Listed> {
    let page = Html::parse_document(page);
    let value = |of: &str, attribute: &str| -> anyhow::Result<String> {
        Ok(page
            .select(&selector(of)?)
            .next()
            .and_then(|found| found.value().attr(attribute))
            .unwrap_or_default()
            .trim()
            .to_owned())
    };
    let key = value("input#publicDataDetailPk", "value")?;
    ensure!(
        is_edition_key(&key),
        "the dataset page names no current edition ({key:?})"
    );
    let title = value(r#"meta[property="og:title"]"#, "content")?;
    ensure!(
        !title.is_empty(),
        "the dataset page gives the edition {key} no title"
    );
    Ok(Listed { key, title })
}

/// The earlier editions a dataset page lists, oldest first: the page's order turned around, since the portal registered
/// many old editions years later, in any order. A list with none, or an edition without its key or its title, is
/// refused: the page is not the list.
fn read_earlier(list: &str) -> anyhow::Result<Vec<Listed>> {
    let page = Html::parse_document(list);
    let mut editions: Vec<Listed> = Vec::new();
    for anchor in page.select(&selector("tr a.openFileDetailPopup")?) {
        let key = anchor
            .value()
            .attr("data-public-pk")
            .unwrap_or_default()
            .trim()
            .to_owned();
        ensure!(
            is_edition_key(&key),
            "the list of earlier editions names an unexpected key {key:?}"
        );
        let title = anchor.text().collect::<String>().trim().to_owned();
        ensure!(
            !title.is_empty(),
            "the list of earlier editions gives the edition {key} no title"
        );
        if !editions.iter().any(|edition| edition.key == key) {
            editions.push(Listed { key, title });
        }
    }
    ensure!(
        !editions.is_empty(),
        "the list of earlier editions names none"
    );
    editions.reverse();
    Ok(editions)
}

/// The file and the 데이터 기준일자 a metadata answer names.
fn read_edition(answer: &str) -> anyhow::Result<Edition> {
    let answer: JsonValue =
        serde_json::from_str(answer).context("the file metadata is not JSON")?;
    let file = answer["atchFileId"].as_str().map_or("", str::trim);
    ensure!(
        !file.is_empty() && file.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
        "the file metadata names no file ({file:?})"
    );
    let base_day = answer["dataSetFileDetailInfo"]["stdrDe"]
        .as_str()
        .filter(|day| !day.is_empty())
        .map(|day| {
            NaiveDate::parse_from_str(day, "%m/%d/%Y")
                .with_context(|| format!("the file metadata names an unexpected day {day:?}"))
        })
        .transpose();
    Ok(Edition {
        file: file.to_owned(),
        base_day,
    })
}

fn is_edition_key(key: &str) -> bool {
    key.starts_with("uddi:")
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_'))
}

/// One 표준데이터.
struct StandardData {
    pk: String,
    operation: String,
}

/// The table a column list names: its service table, its columns and its rows.
struct Columns {
    table: String,
    names: Vec<String>,
    rows: u64,
}

impl StandardData {
    /// Asks `path` and keeps the answer's line: what was asked, when, and the body as it came.
    async fn ask(
        &self,
        kind: &str,
        path: &str,
        query: Vec<(String, String)>,
        http: &Http,
        lines: &mut Vec<String>,
    ) -> anyhow::Result<String> {
        let Answer { status, body, .. } = http
            .text(
                &format!("the 표준데이터 {kind}"),
                http.get(path).query(&query),
            )
            .await?;
        lines.push(serde_json::to_string(&json!({
            "operation": self.operation,
            "kind": kind,
            "request": query,
            "requested_at_utc": Utc::now().to_rfc3339(),
            "http_status": status,
            "body": body,
        }))?);
        Ok(body)
    }
}

#[async_trait]
impl Book for StandardData {
    type Table = Columns;

    /// The page script's own `perPage`.
    const PAGE_ROWS: u64 = 10_000;

    async fn table(&self, http: &Http, lines: &mut Vec<String>) -> anyhow::Result<(Columns, u64)> {
        let query = vec![
            ("pk".to_owned(), self.pk.clone()),
            ("ext".to_owned(), "CSV".to_owned()),
        ];
        let columns = read_columns(&self.ask("columns", COLUMNS, query, http, lines).await?)?;
        let rows = columns.rows;
        Ok((columns, rows))
    }

    async fn page(
        &self,
        table: &Columns,
        number: u64,
        http: &Http,
        lines: &mut Vec<String>,
    ) -> anyhow::Result<Vec<JsonValue>> {
        let mut query = vec![
            ("publicDataPk".to_owned(), self.pk.clone()),
            ("totalCount".to_owned(), table.rows.to_string()),
            ("svcTableNm".to_owned(), table.table.clone()),
            ("perPage".to_owned(), Self::PAGE_ROWS.to_string()),
            ("page".to_owned(), number.to_string()),
        ];
        query.extend(
            table
                .names
                .iter()
                .map(|name| ("colNmList".to_owned(), name.clone())),
        );
        let body = self.ask("rows", ROWS, query, http, lines).await?;
        let rows: Vec<JsonValue> = serde_json::from_str(&body)
            .with_context(|| format!("page {number} is not a JSON array"))?;
        ensure!(
            rows.iter().all(JsonValue::is_object),
            "page {number} holds a row that is not an object"
        );
        Ok(rows)
    }
}

fn read_columns(answer: &str) -> anyhow::Result<Columns> {
    let answer: JsonValue =
        serde_json::from_str(answer).context("the 표준데이터 column list is not JSON")?;
    let table = answer["tableVO"]["svcTableNm"]
        .as_str()
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
        .context("the 표준데이터 column list names no service table")?;
    let names = answer["tableVO"]["colNmList"]
        .as_array()
        .and_then(|names| {
            names
                .iter()
                .map(|name| name.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        })
        .filter(|names| !names.is_empty())
        .context("the 표준데이터 column list has no colNmList of names")?;
    let rows = answer["totalCount"]
        .as_u64()
        .context("the 표준데이터 column list has no totalCount")?;
    Ok(Columns {
        table: table.to_owned(),
        names,
        rows,
    })
}

#[cfg(test)]
mod tests;
