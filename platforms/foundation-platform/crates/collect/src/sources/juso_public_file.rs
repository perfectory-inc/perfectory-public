//! 공개하는 주소: the monthly whole files 주소기반산업지원서비스 gives anyone. One list names a year's months and the file of
//! each that is out; the file is asked by the names the list gave it (the site's own page asks them so, 2026-12-26).

use anyhow::{bail, ensure, Context as _};
use async_trait::async_trait;
use chrono::{Datelike as _, Utc};
use serde::Deserialize;
use serde_json::json;

use crate::{
    data_go_kr::kst_date,
    http::Http,
    mode::files::{Current, Edition, Listed, Shelf},
    source::Source,
    spec::{Dataset, Mode},
};

/// This source's description.
pub const SOURCE: &str = include_str!("../../../../datasets/sources/juso-public-file/source.yaml");

const LIST: &str = "/api/jst/selectAttrbDBDwldList";
const DOWNLOAD: &str = "/api/jst/download";

/// The newest whole file of `dataset`.
///
/// # Errors
/// The dataset is no file.
pub fn of_dataset(dataset: &Dataset) -> anyhow::Result<Vec<Box<dyn Source>>> {
    let Mode::Files(files) = &dataset.mode else {
        bail!("{} is no whole file", dataset.slug);
    };
    Ok(vec![Box::new(Current {
        shelf: Months {
            pk: files.pk.clone(),
        },
        format: files.format,
        year_in_title: files.year_in_title,
    })])
}

#[derive(Deserialize)]
struct Answer {
    results: Lists,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Lists {
    all_month_file_list: Vec<Month>,
}

/// A month of the list; one whose file is not out yet has no names.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Month {
    #[serde(rename = "crtrYm")]
    month: String,
    is_exist: String,
    #[serde(rename = "fileTypeNm")]
    kind: String,
    #[serde(rename = "ctpvClsfCd")]
    region: String,
    #[serde(rename = "fileNm")]
    shown_name: Option<String>,
    #[serde(rename = "tmprFileNm")]
    kept_name: Option<String>,
}

/// The whole files of one 공개 자료, a month each, known by the month (`YYYYMM`).
struct Months {
    pk: String,
}

impl Months {
    /// The months of `year` whose file is out.
    async fn of(&self, year: &str, http: &Http) -> anyhow::Result<Vec<Month>> {
        let asked = json!({"rtlDtaDtlSn": self.pk, "year": year, "month": "12", "expand": "Y"});
        let answer = http
            .text("the list of months", http.post(LIST).json(&asked))
            .await?;
        let answer: Answer = serde_json::from_str(&answer.body)
            .context("the list of months is not what the site gave before")?;
        let mut months = answer.results.all_month_file_list;
        months.retain(|month| month.is_exist == "Y");
        for Month { month, .. } in &months {
            ensure!(
                month.len() == 6 && month.bytes().all(|byte| byte.is_ascii_digit()),
                "the list names an unexpected month {month:?}"
            );
        }
        Ok(months)
    }
}

#[async_trait]
impl Shelf for Months {
    async fn current(&self, http: &Http) -> anyhow::Result<Listed> {
        // A new year has no file of its own until its first month is over.
        let year = kst_date(Utc::now()).year();
        for year in [year, year - 1] {
            let months = self.of(&year.to_string(), http).await?;
            if let Some(newest) = months.into_iter().max_by(|a, b| a.month.cmp(&b.month)) {
                return Ok(Listed {
                    title: newest.shown_name.context("a file without its name")?,
                    key: newest.month,
                });
            }
        }
        bail!("the list has no month whose file is out")
    }

    async fn earlier(&self, _: &Listed, _: &Http) -> anyhow::Result<Vec<Listed>> {
        bail!("the earlier months are not asked: the daily changes are laid on the newest")
    }

    async fn edition(&self, key: &str, _: &Http) -> anyhow::Result<Edition> {
        Ok(Edition {
            file: key.to_owned(),
            base_day: Ok(None),
        })
    }

    async fn download(&self, file: &str, http: &Http) -> anyhow::Result<Vec<u8>> {
        let year = file.get(..4).context("a file is known by its month")?;
        let month = self
            .of(year, http)
            .await?
            .into_iter()
            .find(|month| month.month == file)
            .with_context(|| format!("the list names no file of {file}"))?;
        let query = [
            ("regYmd", year),
            ("reqType", &month.kind),
            ("ctprvnCd", &month.region),
            ("stdde", file),
            ("fileName", month.shown_name.as_deref().unwrap_or_default()),
            (
                "realFileName",
                month.kept_name.as_deref().unwrap_or_default(),
            ),
            ("intFileNo", "0"),
            ("intNum", "0"),
        ];
        http.bytes("the file download", http.get(DOWNLOAD).query(&query))
            .await
    }
}

#[cfg(test)]
mod tests;
