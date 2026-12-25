//! 한국토지주택공사 토지 공고 through data.go.kr: the list over its whole history, and of each notice its detail, which
//! names the files, and its supply list, kept together as one read.
//!
//! The shapes follow the provider's usage guides (2026-02 and 2026-07); no answer has been seen.

use anyhow::{bail, ensure, Context as _};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use collection_domain::CollectionError;
use foundation_shared_kernel::settings;
use outbound_http_infrastructure::ProviderRate;
use reqwest::Url;
use serde_json::{json, Value as JsonValue};

use crate::{
    data_go_kr::{call_gateway, kst_date},
    http::Http,
    mode::posts::{envelope, text, Board, File, Listed, Page, Post, Read},
    spec::{Dataset, Posts},
};

/// This source's description.
pub const SOURCE: &str = include_str!("../../../../datasets/sources/lh/source.yaml");

const SUPPLY: &str = "/lhLeaseNoticeSplInfo1/getLeaseNoticeSplInfo1";

/// `UPP_AIS_TP_CD` of land.
const LAND: &str = "01";

/// The first day the list is asked from.
const HISTORY: &str = "20150101";

/// The gateway's words for a service the account has not applied for.
const REFUSALS: [&str; 3] = [
    "SERVICE_ACCESS_DENIED_ERROR",
    "SERVICE_KEY_IS_NOT_REGISTERED_ERROR",
    "PERMISSION_DENIED",
];

/// The board `dataset` describes, as of `at`.
///
/// # Errors
/// It is none, or the service key is not set.
pub fn board(dataset: &Dataset, at: DateTime<Utc>) -> anyhow::Result<Box<dyn Board>> {
    Ok(Box::new(Lh {
        posts: dataset.posts()?.clone(),
        key: settings::required("DATA_GO_KR_SERVICE_KEY")?
            .trim()
            .to_owned(),
        today: kst_date(at).format("%Y%m%d").to_string(),
        rate: ProviderRate::new("lh"),
    }))
}

struct Lh {
    posts: Posts,
    key: String,
    today: String,
    rate: ProviderRate,
}

type Asked = Vec<(&'static str, String)>;

impl Lh {
    /// One answer: its status and body. The key is in the address, which no error says.
    async fn ask(&self, path: &str, asked: &Asked, http: &Http) -> anyhow::Result<(u16, String)> {
        let label = path.rsplit('/').next().unwrap_or(path);
        let request = http.get(path).query(&[("serviceKey", &self.key)]);
        let call = call_gateway(&self.rate, label, &request.query(asked)).await;
        let (status, body) = call.answer?;
        if let Some(code) = REFUSALS.iter().find(|code| body.contains(**code)) {
            return Err(CollectionError::ProviderAccountActionRequired {
                provider: "data.go.kr".to_owned(),
                reason: (*code).to_owned(),
                message: format!("{label} needs its usage application"),
            }
            .into());
        }
        Ok((status, body))
    }
}

#[async_trait]
impl Board for Lh {
    async fn page(&self, number: u32, http: &Http) -> anyhow::Result<Page> {
        let asked = vec![
            ("PG_SZ", self.posts.page_rows.to_string()),
            ("PAGE", number.to_string()),
            ("UPP_AIS_TP_CD", LAND.to_owned()),
            ("PAN_ST_DT", HISTORY.to_owned()),
            ("PAN_ED_DT", self.today.clone()),
        ];
        let (status, body) = self.ask(&self.posts.list, &asked, http).await?;
        ensure!(status == 200, "the list answered HTTP {status}");
        page(body, number, self.posts.page_rows)
    }

    async fn post(&self, listed: &Listed, http: &Http) -> anyhow::Result<Post> {
        let asked = asked(listed)?;
        let (status, detail) = self.ask(&self.posts.post, &asked, http).await?;
        match status {
            200 => {}
            400 | 404 | 410 => return Ok(Post::Gone(status)),
            _ => bail!("the detail answered HTTP {status}"),
        }
        let detail: JsonValue = serde_json::from_str(&detail).context("the detail")?;
        let (status, supply) = self.ask(SUPPLY, &asked, http).await?;
        let supply = serde_json::from_str(&supply).unwrap_or(JsonValue::String(supply));
        Ok(Post::Found {
            files: files(&detail),
            body: json!({"detail": detail, "supply": {"http_status": status, "answer": supply}}),
        })
    }

    fn line(&self, read: Read<'_>) -> JsonValue {
        envelope("lh", read)
    }
}

/// The rows of every `name` in an answer, an array of objects that each hold some lists.
fn rows<'a>(answer: &'a JsonValue, name: &'a str) -> impl Iterator<Item = &'a JsonValue> {
    let parts = answer.as_array().into_iter().flatten();
    parts.flat_map(move |part| part[name].as_array().into_iter().flatten())
}

/// The notices of list page `number`, and how many the provider says there are.
fn page(body: String, number: u32, page_rows: u32) -> anyhow::Result<Page> {
    let answer: JsonValue = serde_json::from_str(&body).context("the list")?;
    ensure!(
        rows(&answer, "resHeader").any(|header| header["SS_CODE"] == "Y"),
        "the list carries no successful resHeader"
    );
    let rows: Vec<Listed> = rows(&answer, "dsList")
        .filter_map(|row| {
            Some(Listed {
                id: text(row, "PAN_ID")?,
                row: row.clone(),
            })
        })
        .collect();
    let total = rows.first().and_then(|row| text(&row.row, "ALL_CNT"));
    let total = total.and_then(|total| total.replace(',', "").parse::<u64>().ok());
    let read = u64::from(number) * u64::from(page_rows);
    Ok(Page {
        last: rows.len() < page_rows as usize || total.is_some_and(|total| read >= total),
        rows,
        total,
        served: Some(body),
    })
}

/// What the detail and the supply list of a notice are asked by.
fn asked(listed: &Listed) -> anyhow::Result<Asked> {
    let mut asked = Vec::new();
    for name in [
        "SPL_INF_TP_CD",
        "CCR_CNNT_SYS_DS_CD",
        "PAN_ID",
        "UPP_AIS_TP_CD",
    ] {
        let value = text(&listed.row, name);
        asked.push((name, value.with_context(|| format!("it lists no {name}"))?));
    }
    asked.extend(text(&listed.row, "AIS_TP_CD").map(|kind| ("AIS_TP_CD", kind)));
    Ok(asked)
}

/// The files a detail names, in its order.
fn files(detail: &JsonValue) -> Vec<File> {
    rows(detail, "dsAhflInfo")
        .map(|file| {
            let url = text(file, "AHFL_URL");
            let id = url.as_deref().and_then(|url| {
                let url = Url::parse(url).ok()?;
                let id = url.query_pairs().find(|(name, _)| name == "fileid");
                id.map(|(_, id)| id.into_owned())
            });
            File::named(text(file, "CMN_AHFL_NM"), id, None, url)
        })
        .collect()
}

#[cfg(test)]
mod tests;
