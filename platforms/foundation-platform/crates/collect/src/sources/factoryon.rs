//! 공장설립온라인지원시스템 (factoryon.go.kr): the 분양 및 처분신청 공고 board, a page of HTML a list page and one a post.
//!
//! The site refuses by a status or by another page. Either one stops the run at once.

use anyhow::Context as _;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use collection_domain::CollectionError;
use regex::Regex;
use reqwest::Url;
use scraper::Html;
use serde_json::{json, Value as JsonValue};

use crate::{
    html::{folded, selector},
    http::Http,
    mode::posts::{envelope, Board, File, Listed, Page, Post, Read},
    spec::{Dataset, Posts},
};

/// This source's description.
pub const SOURCE: &str = include_str!("../../../../datasets/sources/factoryon/source.yaml");

/// Where a post's files are.
const FILES: &str = "/bbs/atchFileDownload.do";

/// The board `dataset` describes.
///
/// # Errors
/// It is none.
pub fn board(dataset: &Dataset, _: DateTime<Utc>) -> anyhow::Result<Box<dyn Board>> {
    Ok(Box::new(FactoryOn(dataset.posts()?.clone())))
}

struct FactoryOn(Posts);

#[async_trait]
impl Board for FactoryOn {
    async fn page(&self, number: u32, http: &Http) -> anyhow::Result<Page> {
        let request = http.get(&self.0.list).query(&[("pageIndex", number)]);
        page(
            &http.text("the list", request).await?.body,
            self.0.page_rows,
        )
    }

    async fn post(&self, listed: &Listed, http: &Http) -> anyhow::Result<Post> {
        let request = http.get(&self.0.post).query(&[("selectBbsSn", &listed.id)]);
        let html = http.text("a post", request).await?.body;
        let files = files(&html, http)?;
        Ok(Post::Found {
            body: json!({ "html": html }),
            files,
        })
    }

    fn line(&self, read: Read<'_>) -> JsonValue {
        envelope("factoryon", read)
    }
}

/// The posts of one list page. The board numbers its posts from 1, so the first row's number counts them.
fn page(html: &str, page_rows: u32) -> anyhow::Result<Page> {
    let document = Html::parse_document(html);
    if document
        .select(&selector("table.cellType_b")?)
        .next()
        .is_none()
    {
        return Err(refused("a page that is not the list"));
    }
    let (row, cell) = (selector("table.cellType_b tbody tr")?, selector("td")?);
    let (link, icon) = (selector("a[href]")?, selector("img")?);
    let view = Regex::new(r"fnSelectView\(\s*([0-9]+)\s*\)")?;
    let mut numbers: Vec<u64> = Vec::new();
    let rows: Vec<Listed> = document
        .select(&row)
        .filter_map(|row| {
            let cells: Vec<_> = row.select(&cell).collect();
            let link = cells.get(2)?.select(&link).next()?;
            let id = view.captures(link.value().attr("href")?)?[1].to_owned();
            let text = |place: usize| cells.get(place).map(|cell| folded(*cell));
            numbers.extend(text(0).and_then(|number| number.parse::<u64>().ok()));
            let file = cells
                .get(5)
                .is_some_and(|cell| cell.select(&icon).next().is_some());
            let row = json!({
                "bbs_sn": id,
                "number": text(0),
                "kind": text(1),
                "title": folded(link),
                "publisher": text(3),
                "notice_date": text(4),
                "has_attachment": file,
                "period": text(6),
            });
            Some(Listed { id, row })
        })
        .collect();
    Ok(Page {
        total: numbers.iter().max().copied(),
        last: rows.len() < page_rows as usize || numbers.contains(&1),
        rows,
        served: None,
    })
}

/// The files one post names, in its order.
fn files(html: &str, http: &Http) -> anyhow::Result<Vec<File>> {
    let document = Html::parse_document(html);
    let (row, header, data) = (selector("tr")?, selector("th")?, selector("td")?);
    let titled = document.select(&row).any(|row| {
        let header = row.select(&header).next().map(folded);
        header.as_deref() == Some("제목") && row.select(&data).next().is_some()
    });
    if !titled {
        return Err(refused("a page that holds no post"));
    }
    let named = selector("a.txt_file[href]")?;
    document
        .select(&named)
        .filter_map(|link| {
            let path = format!("/{}", link.value().attr("href")?.trim_start_matches('/'));
            path.starts_with(FILES).then(|| (link, http.url(&path)))
        })
        .map(|(link, url)| {
            let parsed = Url::parse(&url).context("a file's address")?;
            let said = |name: &str| {
                let mut said = parsed.query_pairs();
                said.find_map(|(key, value)| (key == name).then(|| value.into_owned()))
            };
            let id = said("atchmnflManageNo").zip(said("atchmnflSn"));
            let title = Some(folded(link)).filter(|title| !title.is_empty());
            let id = id.map(|(group, place)| format!("{group}/{place}"));
            Ok(File::named(title, id, None, Some(url)))
        })
        .collect()
}

fn refused(what: &str) -> anyhow::Error {
    CollectionError::ProviderAcquisitionBlocked(format!("factoryon.go.kr answered {what}")).into()
}

#[cfg(test)]
mod tests;
