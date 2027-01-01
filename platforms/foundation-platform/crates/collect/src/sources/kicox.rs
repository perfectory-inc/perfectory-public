//! 한국산업단지공단 (kicox.or.kr): the 임대/분양 board, a page of HTML a list page and one a post.
//!
//! The ids are read from the calls the page itself makes (`bbsArticleDet`, `fnFileDownload`).

use anyhow::ensure;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use regex::Regex;
use scraper::Html;
use serde_json::{json, Value as JsonValue};

use crate::{
    html::{folded, selector},
    http::Http,
    mode::posts::{envelope, Board, File, Listed, Page, Post, Read},
    spec::{Dataset, Posts},
};

/// This source's description.
pub const SOURCE: &str = include_str!("../../../../datasets/sources/kicox/source.yaml");

/// The site's menu the board is under, which every request says.
const MENU: (&str, &str) = ("menuId", "MENU_00000265");

/// Where a post's files are: `<the file's number>/<its id>`.
const FILES: &str = "/api/fnFile/commonFileDownload";

/// The board `dataset` describes.
///
/// # Errors
/// It is none.
pub fn board(dataset: &Dataset, _: DateTime<Utc>) -> anyhow::Result<Box<dyn Board>> {
    Ok(Box::new(Kicox(dataset.posts()?.clone())))
}

struct Kicox(Posts);

#[async_trait]
impl Board for Kicox {
    async fn page(&self, number: u32, http: &Http) -> anyhow::Result<Page> {
        let request = http.get(&self.0.list).query(&[MENU]);
        let request = request.query(&[("pageIndex", number)]);
        let html = http.text("the list", request).await?.body;
        http.read_of("the list", &html, page(&html, number, self.0.page_rows))
    }

    async fn post(&self, listed: &Listed, http: &Http) -> anyhow::Result<Post> {
        let request = http
            .get(&self.0.post)
            .query(&[MENU, ("bbsSeq", &listed.id)]);
        let html = match http.text_or_gone("a post", request).await? {
            Ok(answer) => answer.body,
            Err(status) => return Ok(Post::Gone(status.as_u16())),
        };
        let files = http.read_of("a post", &html, files(&html, http))?;
        Ok(Post::Found {
            body: json!({ "html": html }),
            files,
        })
    }

    fn line(&self, read: Read<'_>) -> JsonValue {
        envelope("kicox", read)
    }
}

/// The posts of list page `number`, and how many the page says there are.
fn page(html: &str, number: u32, page_rows: u32) -> anyhow::Result<Page> {
    let document = Html::parse_document(html);
    ensure!(
        document.select(&selector("table.board")?).next().is_some(),
        "the page is not the list"
    );
    let (row, link) = (selector("table.board tbody tr")?, selector("td.cont a")?);
    let (date, icon) = (selector("td.b_date")?, selector("img[alt]")?);
    let views = selector(r#"td[data-cell-header="조회"]"#)?;
    let call = Regex::new(r"bbsArticleDet\(\s*'([0-9]+)'\s*\)")?;
    let rows: Vec<Listed> = document
        .select(&row)
        .filter_map(|row| {
            let link = row.select(&link).next()?;
            let id = call.captures(link.value().attr("onclick")?)?[1].to_owned();
            let file = row
                .select(&icon)
                .any(|icon| icon.value().attr("alt") == Some("첨부파일"));
            let row = json!({
                "bbs_seq": id,
                "title": folded(link),
                "registered_on": row.select(&date).next().map(folded),
                "has_attachment": file,
                "views": row.select(&views).next().map(folded),
            });
            Some(Listed { id, row })
        })
        .collect();
    let total = document
        .select(&selector("p.totalBoard span.num")?)
        .next()
        .and_then(|total| folded(total).replace(',', "").parse::<u64>().ok());
    let read = u64::from(number) * u64::from(page_rows);
    Ok(Page {
        last: rows.is_empty() || total.is_some_and(|total| read >= total),
        rows,
        total,
        served: None,
    })
}

/// The files one post names, in its order.
///
/// # Errors
/// The page holds no post: the site's own error page, not a post that is gone.
fn files(html: &str, http: &Http) -> anyhow::Result<Vec<File>> {
    let document = Html::parse_document(html);
    let title = selector("div.thead p.tit")?;
    ensure!(
        document.select(&title).next().is_some(),
        "the page holds no post"
    );
    let (item, title) = (selector("div.fileDwn li")?, selector("p.tit")?);
    let button = selector("button[onclick]")?;
    let call = Regex::new(r"fnFileDownload\(\s*'([0-9]+)'\s*,\s*'([0-9A-Za-z-]+)'\s*\)")?;
    let files = document.select(&item).map(|item| {
        let id = item
            .select(&button)
            .filter_map(|button| button.value().attr("onclick"))
            .find_map(|onclick| call.captures(onclick))
            .map(|call| format!("{}/{}", &call[1], &call[2]));
        let url = id.as_ref().map(|id| http.url(&format!("{FILES}/{id}")));
        File::named(item.select(&title).next().map(folded), id, None, url)
    });
    Ok(files.collect())
}

#[cfg(test)]
mod tests;
