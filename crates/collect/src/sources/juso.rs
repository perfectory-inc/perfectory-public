//! 주소정보 전자지도 변동자료: one address answers every code, as a run of records, each a header of 100 bytes and the zip
//! it names. The wire is the provider's guide (국가주소연계서비스 변동자료 연계서비스 가이드 §3) and its own client's.

use anyhow::{anyhow, bail, ensure, Context as _};
use async_trait::async_trait;
use bytes::Bytes;
use chrono::NaiveDate;
use collection_domain::CollectionError;
use foundation_shared_kernel::settings;
use serde_json::json;

use crate::{
    http::{Answer, Http},
    mode::windows::{Feed, Given},
    spec::{FileFormat, Spec, WindowRules, Windows},
};

/// This source's description.
pub const SOURCE: &str =
    include_str!("../../../../datasets/sources/juso-electronic-map-bulk/source.yaml");

const HEADER_BYTES: usize = 100;
const DATE: &str = "%Y%m%d";
/// The code of a file, and of a day the provider made none: a weekend, a holiday, or nothing changed.
const FILE: &str = "P0000";
const NO_FILE: &str = "E1001";

/// The provider, asked with our key.
///
/// # Errors
/// There is no key, or `spec` gives nothing by the day.
pub fn feed(spec: &Spec) -> anyhow::Result<Box<dyn Feed>> {
    let key = settings::required("FOUNDATION_PLATFORM_JUSO_APP_KEY")?;
    Ok(Box::new(Changes::new(spec.windows()?, &key)))
}

pub(crate) struct Changes {
    path: String,
    /// It is asked in the address: no error may show one.
    key: String,
    refused_by: Vec<String>,
}

impl Changes {
    pub(crate) fn new(rules: &WindowRules, key: &str) -> Self {
        Self {
            path: rules.path.clone(),
            key: key.trim().to_owned(),
            refused_by: rules.refused_by.clone(),
        }
    }
}

#[async_trait]
impl Feed for Changes {
    /// The days are always named: the provider otherwise picks them by what it gave last, and a lost run loses its files.
    /// `retry_in` asks for the files it made again, too.
    async fn ask(
        &self,
        asked: &Windows,
        from: NaiveDate,
        to: NaiveDate,
        http: &Http,
    ) -> anyhow::Result<Vec<Given>> {
        let day = |day: NaiveDate| day.format(DATE).to_string();
        let (from, to) = (day(from), day(to));
        let request = http.get(&self.path).query(&[
            ("app_key", self.key.as_str()),
            ("date_gb", asked.change.as_str()),
            ("cntc_cd", asked.code.as_str()),
            ("retry_in", "Y"),
            ("req_dt", from.as_str()),
            ("req_dt2", to.as_str()),
        ]);
        let answer = http.answer("the changes", request).await?;
        files(&asked.code, &self.refused_by, &answer)
    }

    /// `<the file's name>-<daily|retry>-<the day it was made>`, the name ending in the day it stands for.
    fn day_of(&self, id: &str) -> Option<NaiveDate> {
        let mut parts = id.rsplit('-').skip(1);
        matches!(parts.next(), Some("daily" | "retry")).then_some(())?;
        NaiveDate::parse_from_str(parts.next()?, DATE).ok()
    }
}

/// The files of an answer. Its days answer one by one, a file one day and [`NO_FILE`] the next; an answer refused as a
/// whole has an empty body and the code in a header.
fn files(asked: &str, refused_by: &[String], answer: &Answer<Bytes>) -> anyhow::Result<Vec<Given>> {
    let said = |name: &str| {
        let value = answer.headers.get(name)?.to_str().ok()?.trim();
        (!value.is_empty()).then(|| value.to_owned())
    };
    let records = records(&answer.body)?;
    if let Some(count) = said("total_count") {
        ensure!(
            count.parse::<usize>() == Ok(records.len()),
            "the answer announces {count:?} records and holds {}",
            records.len()
        );
    }
    let whole = said("err_code");
    let codes = || {
        let each = records.iter().map(|record| record.result_code.as_str());
        whole.as_deref().into_iter().chain(each)
    };
    if let Some(code) = codes().find(|code| refused_by.iter().any(|refused| refused == code)) {
        let refused = format!("the provider refuses the key or the code {asked}: {code}");
        return Err(CollectionError::ProviderAcquisitionBlocked(refused).into());
    }
    if let Some(code) = codes().find(|code| ![FILE, NO_FILE].contains(code)) {
        bail!("the provider answers {code} for {asked}");
    }
    ensure!(
        codes().next().is_some(),
        "the answer has neither a code nor a record"
    );
    records
        .into_iter()
        .filter(|record| !record.file_name.is_empty())
        .map(|record| record.given(asked))
        .collect()
}

/// One record. A blank `file_name` is a day's own answer, without a file.
struct Record {
    sequence: String,
    base_date: String,
    file_name: String,
    result_code: String,
    request_code: String,
    retry: bool,
    created_date: String,
    bytes: Bytes,
}

fn records(body: &Bytes) -> anyhow::Result<Vec<Record>> {
    let (mut rest, mut records) = (body.clone(), Vec::new());
    while !rest.is_empty() {
        ensure!(
            rest.len() >= HEADER_BYTES,
            "the answer ends inside a header ({} bytes)",
            rest.len()
        );
        let (mut record, size) = Record::read(&rest.split_to(HEADER_BYTES))?;
        ensure!(
            rest.len() >= size,
            "the answer ends inside a file ({} of {size} bytes)",
            rest.len()
        );
        record.bytes = rest.split_to(size);
        records.push(record);
    }
    Ok(records)
}

impl Record {
    /// What a header says, and the bytes of the file after it.
    fn read(header: &[u8]) -> anyhow::Result<(Self, usize)> {
        let header = std::str::from_utf8(header).context("a header is not ASCII")?;
        let field = |start: usize, end: usize| {
            header
                .get(start..end)
                .map(|text| {
                    text.trim_matches(|c: char| c.is_whitespace() || c == '\0')
                        .to_owned()
                })
                .ok_or_else(|| anyhow!("a header is not ASCII"))
        };
        let file_name = field(10, 60)?;
        ensure!(
            file_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')),
            "a header names an unexpected file {file_name:?}"
        );
        let size = field(60, 70)?;
        let size = size
            .parse::<usize>()
            .with_context(|| format!("a header gives the size {size:?}"))?;
        // No bytes follow a blank name, whatever its size says: the provider's own client skips them so.
        let size = if file_name.is_empty() { 0 } else { size };
        let record = Self {
            sequence: field(0, 2)?,
            base_date: field(2, 10)?,
            file_name,
            result_code: field(70, 75)?,
            request_code: field(75, 81)?,
            retry: match field(81, 82)?.as_str() {
                "Y" => true,
                "N" | "" => false,
                other => bail!("a header has the retry flag {other:?}"),
            },
            created_date: field(82, 90)?,
            bytes: Bytes::new(),
        };
        Ok((record, size))
    }

    fn given(self, asked: &str) -> anyhow::Result<Given> {
        ensure!(
            self.request_code == asked,
            "the answer for {asked} holds a file of {}",
            self.request_code
        );
        ensure!(
            self.result_code == FILE,
            "the file {} has the code {}",
            self.file_name,
            self.result_code
        );
        FileFormat::Zip
            .check(&self.bytes)
            .with_context(|| self.file_name.clone())?;
        Ok(Given {
            id: self.id(),
            day: NaiveDate::parse_from_str(&self.base_date, DATE).ok(),
            said: json!({"juso_header": {
                "file_sequence": self.sequence,
                "base_date": self.base_date,
                "file_name": self.file_name,
                "result_code": self.result_code,
                "request_code": self.request_code,
                "retry": self.retry,
                "created_date": self.created_date,
            }}),
            name: self.file_name,
            bytes: self.bytes,
        })
    }

    /// The file's name, whether it was made again, and the day it was made, in the key's alphabet.
    fn id(&self) -> String {
        let name = self
            .file_name
            .to_ascii_lowercase()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        format!(
            "{}-{}-{}",
            name.trim_end_matches("-zip"),
            if self.retry { "retry" } else { "daily" },
            self.created_date
        )
    }
}

#[cfg(test)]
pub(crate) mod tests;
