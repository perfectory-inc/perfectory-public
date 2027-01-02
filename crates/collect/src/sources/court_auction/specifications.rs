//! 매각물건명세서: a PDF asked once per version, for the court writes each asking in its view log.
//!
//! A version is three requests, as the screen and its viewer make them: the log step on the site's sessions, then the
//! viewer's info and its download in our own name. A CAPTCHA or a login page, a 403 or a 429 of the viewer ends the
//! specifications of the run; none is solved or passed.

use std::{
    collections::{BTreeMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use anyhow::Context as _;
use chrono::NaiveDate;
use foundation_shared_kernel::ObjectKeyPrefix;
use futures_util::stream::{self, StreamExt as _};
use reqwest::{Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as JsonValue};
use tokio::time::Instant;

use super::{
    asking::{at, body, constant, Asking, Question},
    due::ymd,
    text, PARTS,
};
use crate::{
    bronze::Bronze,
    bronze_line_objects::JsonLinesWriter,
    media_store::{spool_response, store_spooled_document, MediaStore, Stored},
    seen::Seen,
    sources::onbid,
    spec::Spec,
};

/// When and where a specification is asked.
#[derive(Clone, Debug, Deserialize)]
pub struct SaleSpecifications {
    pub dataset_slug: String,
    pub operation: String,
    pace_group: String,
    /// A field of its line, and the field of a 사건상세's row for a property that it is read from.
    key_fields: BTreeMap<String, String>,
    document_id_field: String,
    orv_field: String,
    real_kind_field: String,
    real_kind_value: String,
    bid_kind_field: String,
    opens: Vec<Opening>,
    log: LogStep,
    pub(super) viewer: Viewer,
    captcha_marker: String,
    max_file_bytes: u64,
    at_once: usize,
}

/// The screen opens it from `days_before` the day of `date_field` on.
#[derive(Clone, Debug, Deserialize)]
struct Opening {
    bid_kind: String,
    date_field: String,
    days_before: i64,
}

/// The step whose answer names the viewer and what it is opened with.
#[derive(Clone, Debug, Deserialize)]
struct LogStep {
    path: String,
    headers: BTreeMap<String, String>,
    request_object: String,
    request_constants: BTreeMap<String, String>,
    result_pointer: String,
    url_field: String,
    param_field: String,
}

/// The court's document viewer.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Viewer {
    pub(super) base_url: String,
    info_path: String,
    info_request_object: String,
    info_constants: BTreeMap<String, String>,
    download_path: String,
    download_request_object: String,
    download_constants: BTreeMap<String, String>,
    headers: BTreeMap<String, String>,
    watermark_template: String,
}

/// A version a case's answer offers of one of its properties.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Offered {
    court_office_code: String,
    case_no: String,
    item_seq: String,
    document_id: String,
    orv_param: String,
    /// The first day the screen opens it.
    opens_on: NaiveDate,
}

impl Offered {
    /// What it is called in what was seen.
    fn version(&self) -> String {
        [
            self.court_office_code.as_str(),
            &self.case_no,
            &self.item_seq,
            &self.document_id,
        ]
        .join(&PARTS.to_string())
    }
}

/// The version `spec`, a 사건상세's row for a property, offers, when the screen would show its button: a real property with a
/// document, whose bid kind says when it opens.
pub fn offered(specs: &SaleSpecifications, spec: &JsonValue) -> Option<Offered> {
    if text(&spec[&specs.real_kind_field]).as_ref() != Some(&specs.real_kind_value) {
        return None;
    }
    let bid_kind = text(&spec[&specs.bid_kind_field])?;
    let opens = specs
        .opens
        .iter()
        .filter(|opening| opening.bid_kind == bid_kind);
    let opens_on = opens
        .filter_map(|opening| {
            ymd(&spec[&opening.date_field])?
                .checked_sub_signed(chrono::Duration::days(opening.days_before))
        })
        .min()?;
    let key = |name: &str| text(&spec[specs.key_fields.get(name)?]);
    Some(Offered {
        court_office_code: key("court_office_code")?,
        case_no: key("case_no")?,
        item_seq: key("item_seq")?,
        document_id: text(&spec[&specs.document_id_field])?,
        orv_param: text(&spec[&specs.orv_field])?,
        opens_on,
    })
}

/// Those of `offered` that are open today and neither stored nor gone, each once, the soonest opened first.
pub fn owed(offered: Vec<Offered>, seen: &Seen, today: NaiveDate) -> Vec<Offered> {
    let mut asked = HashSet::new();
    let mut owed: Vec<_> = offered
        .into_iter()
        .filter(|spec| spec.opens_on <= today)
        .filter(|spec| seen.get(&spec.version()).is_none() && asked.insert(spec.version()))
        .collect();
    owed.sort_by_key(|spec| (spec.opens_on, spec.version()));
    owed
}

/// What one version came to.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    /// It is in the store.
    Stored,
    /// A CAPTCHA or a login page came: not solved, and nothing more is asked of the viewer.
    Captcha,
    /// The log step or the viewer names no document.
    NoDocument,
    /// There is no such file to ask for again.
    Gone,
    /// It is too large, or of no known format.
    NotStored,
    /// Anything else: asked again by the next run.
    Failed,
}

/// Whether an answer says the file does not exist. Any other 4xx refuses the asking, not the file.
fn says_gone(status: StatusCode) -> bool {
    matches!(status, StatusCode::NOT_FOUND | StatusCode::GONE)
}

/// What a run read of the specifications; their lines went to Bronze as they came.
#[derive(Debug, Default, Serialize)]
pub struct Specifications {
    owed: usize,
    asked: usize,
    stored: usize,
    deduplicated: usize,
    failed: usize,
    bytes_stored: u64,
    /// The viewer refused the run, or asked for a person.
    pub refused: bool,
}

/// What the versions of a run share.
struct Viewing<'a> {
    specs: &'a SaleSpecifications,
    http: reqwest::Client,
    prefix: ObjectKeyPrefix,
    store: MediaStore<'a>,
    refused: AtomicBool,
}

/// Asks `wanted` until `until`, or until the viewer refuses, and lands the lines as they come.
///
/// # Errors
/// The store or the ledger refuses; what was read lands all the same.
pub async fn read(
    spec: &Spec,
    specs: &SaleSpecifications,
    asking: &Asking<'_>,
    wanted: &[Offered],
    out: &mut Bronze<'_>,
    until: Instant,
) -> anyhow::Result<Specifications> {
    let viewing = Viewing {
        specs,
        http: reqwest::Client::builder()
            .user_agent(&spec.user_agent)
            .timeout(Duration::from_secs(spec.request_timeout_seconds))
            .build()
            .context("failed to build the document viewer's HTTP client")?,
        prefix: onbid::media_prefix()?,
        store: out.media.context("the documents have no store")?,
        refused: AtomicBool::new(false),
    };
    let mut lines = out.parts(&specs.operation)?;
    let read = into(&viewing, asking, wanted, &mut lines, until).await;
    out.came(&lines.finish().await?);
    read
}

async fn into(
    viewing: &Viewing<'_>,
    asking: &Asking<'_>,
    wanted: &[Offered],
    lines: &mut JsonLinesWriter<'_>,
    until: Instant,
) -> anyhow::Result<Specifications> {
    // Built here, run only as the stream polls them: a closure held by the stream is not general enough to be sent.
    let reads: Vec<_> = wanted
        .iter()
        .map(|spec| viewing.one(asking, spec, until))
        .collect();
    let mut answers = stream::iter(reads).buffered(viewing.specs.at_once.max(1));
    let mut read = Specifications {
        owed: wanted.len(),
        ..Specifications::default()
    };
    while let Some(answer) = answers.next().await {
        let Some((line, outcome, stored)) = answer? else {
            continue;
        };
        read.asked += 1;
        read.failed += usize::from(outcome == Outcome::Failed);
        match stored {
            Some(Stored::New(media)) => {
                read.stored += 1;
                read.bytes_stored += media.size_bytes;
            }
            Some(Stored::Deduplicated(_)) => read.deduplicated += 1,
            _ => {}
        }
        lines.push_group(&[line]).await?;
    }
    drop(answers);
    read.refused = viewing.refused.load(Ordering::SeqCst);
    Ok(read)
}

/// A version's line, what it came to and what the store did.
type Viewed = (String, Outcome, Option<Stored>);

impl Viewing<'_> {
    /// One version; none when there is no time for it or the viewer refused the run.
    async fn one(
        &self,
        asking: &Asking<'_>,
        spec: &Offered,
        until: Instant,
    ) -> anyhow::Result<Option<Viewed>> {
        if Instant::now() >= until || self.refused.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let at = asking.now();
        let mut facts = json!({});
        let Some((outcome, stored)) = self.fetch(asking, spec, &mut facts, until).await? else {
            return Ok(None);
        };
        if outcome == Outcome::Captcha {
            self.refused.store(true, Ordering::SeqCst);
            tracing::warn!("courtauction.go.kr: the viewer asked for a person; no further specification is asked");
        }
        let media = match &stored {
            Some(Stored::New(media) | Stored::Deduplicated(media)) => Some(media),
            _ => None,
        };
        let line = json!({
            "operation": self.specs.operation,
            "request": {
                "court_office_code": spec.court_office_code,
                "case_no": spec.case_no,
                "item_seq": spec.item_seq,
                "document_id": spec.document_id,
            },
            "requested_at_utc": at.to_rfc3339(),
            "outcome": outcome,
            "sha256": media.map(|media| &media.sha256),
            "media_format": media.map(|media| &media.media_format),
            "size_bytes": media.map(|media| media.size_bytes),
            "facts": facts,
        });
        Ok(Some((line.to_string(), outcome, stored)))
    }

    /// The log step, the viewer's info, then the file.
    async fn fetch(
        &self,
        asking: &Asking<'_>,
        spec: &Offered,
        facts: &mut JsonValue,
        until: Instant,
    ) -> anyhow::Result<Option<(Outcome, Option<Stored>)>> {
        let ended = |outcome| Ok(Some((outcome, None)));
        let (specs, viewer) = (self.specs, &self.specs.viewer);
        let question = Question {
            operation: &specs.operation,
            path: &specs.log.path,
            headers: &specs.log.headers,
            pace_group: &specs.pace_group,
            body: specs.log_body(spec),
            print: None,
        };
        let Some(answer) = asking.ask(question, until).await? else {
            return Ok(None);
        };
        facts["log_http_status"] = answer.line["http_status"].clone();
        if let Err((why, _)) = &answer.read {
            facts["failure"] = json!(why);
            return ended(Outcome::Failed);
        }
        let opened = at(answer.data(), &specs.log.result_pointer);
        let opened = |field: &str| text(&opened?[field]);
        let (Some(url), Some(param)) =
            (opened(&specs.log.url_field), opened(&specs.log.param_field))
        else {
            return ended(Outcome::NoDocument);
        };
        if !url.starts_with(&viewer.base_url) {
            facts["failure"] = json!(format!("the log step names a viewer elsewhere: {url}"));
            return ended(Outcome::Failed);
        }

        let param = (specs.log.param_field.clone(), json!(param));
        let info = body(
            &viewer.info_request_object,
            [param].into_iter().chain(constant(&viewer.info_constants)),
        );
        let answer = match self.post(&viewer.info_path, &info).await {
            Ok(answer) => answer,
            Err(why) => {
                facts["failure"] = json!(why);
                return ended(Outcome::Failed);
            }
        };
        let status = answer.status();
        facts["info_http_status"] = json!(status.as_u16());
        if says_gone(status) {
            return ended(Outcome::Gone);
        }
        let page = answer.text().await.unwrap_or_default();
        if self.asks_for_a_person(&page) {
            return ended(Outcome::Captcha);
        }
        if !status.is_success() {
            self.refused_by(asking, status);
            return ended(Outcome::Failed);
        }
        let info: JsonValue = serde_json::from_str(&page).unwrap_or_default();
        let Some((download, record)) = specs.download_body(&info["data"], &spec.document_id) else {
            return ended(Outcome::NoDocument);
        };
        for (name, value) in record {
            facts[name] = json!(value);
        }

        let file = match self.post(&viewer.download_path, &download).await {
            Ok(file) => file,
            Err(why) => {
                facts["failure"] = json!(why);
                return ended(Outcome::Failed);
            }
        };
        let status = file.status();
        facts["file_http_status"] = json!(status.as_u16());
        if says_gone(status) {
            return ended(Outcome::Gone);
        }
        if !status.is_success() {
            self.refused_by(asking, status);
            return ended(Outcome::Failed);
        }
        if file
            .content_length()
            .is_some_and(|length| length > specs.max_file_bytes)
        {
            return ended(Outcome::NotStored);
        }
        // It goes to disk as it comes and is sent from there: it is not held whole.
        let spooled = match spool_response(file, specs.max_file_bytes).await {
            Ok(spooled) => spooled,
            Err(error) => {
                facts["failure"] = json!(format!("reading the file failed: {error:#}"));
                return ended(Outcome::Failed);
            }
        };
        // What is no known format can be the viewer's own page.
        if !spooled.shown && self.asks_for_a_person(&String::from_utf8_lossy(&spooled.start)) {
            return ended(Outcome::Captcha);
        }
        let stored = store_spooled_document(&spooled, &self.prefix, self.store).await?;
        let outcome = match &stored {
            Stored::New(_) | Stored::Deduplicated(_) => Outcome::Stored,
            Stored::Gone => Outcome::Gone,
            Stored::Oversize | Stored::UnknownFormat => Outcome::NotStored,
        };
        Ok(Some((outcome, Some(stored))))
    }

    async fn post(&self, path: &str, body: &JsonValue) -> Result<Response, String> {
        let viewer = &self.specs.viewer;
        let url = format!("{}{path}", viewer.base_url.trim_end_matches('/'));
        let mut request = self.http.post(url).json(body);
        for (name, value) in &viewer.headers {
            request = request.header(name, value);
        }
        let answer = request.send().await;
        answer.map_err(|error| format!("POST failed: {error}"))
    }

    fn asks_for_a_person(&self, page: &str) -> bool {
        page.to_lowercase().contains(&self.specs.captcha_marker)
    }

    /// The viewer has no session to renew: a status the site blocks with ends the specifications of the run.
    fn refused_by(&self, asking: &Asking<'_>, status: StatusCode) {
        if asking.blocks_with(status.as_u16()) {
            self.refused.store(true, Ordering::SeqCst);
            tracing::warn!(%status, "courtauction.go.kr: the viewer refused the run; no further specification is asked");
        }
    }
}

impl SaleSpecifications {
    /// What the log step sends, as the screen sends it.
    fn log_body(&self, spec: &Offered) -> JsonValue {
        let key = self.key_fields.iter().map(|(name, field)| {
            let value = match name.as_str() {
                "court_office_code" => &spec.court_office_code,
                "case_no" => &spec.case_no,
                _ => &spec.item_seq,
            };
            (field.clone(), json!(value))
        });
        let document = [
            (self.orv_field.clone(), json!(spec.orv_param)),
            (self.document_id_field.clone(), json!(spec.document_id)),
        ];
        body(
            &self.log.request_object,
            key.chain(document)
                .chain(constant(&self.log.request_constants)),
        )
    }

    /// What the download sends, made of the viewer's info as its screen makes it (SGVO201M01 `docMerge_setReqParam`), and
    /// what the line keeps of the record: never a person's name. None when the info names no record.
    fn download_body(
        &self,
        info: &JsonValue,
        document_id: &str,
    ) -> Option<(JsonValue, [(&'static str, String); 3])> {
        let case = info.get("dma_csInf")?;
        let records = info["dlt_rcrd"].as_array()?;
        let record = records
            .iter()
            .find(|record| text(&record["ecdocId"]).as_deref() == Some(document_id))
            .or_else(|| records.first())?;
        let field = |of: &JsonValue, name: &str| text(&of[name]).unwrap_or_default();
        let written = field(record, "kofileCrtrHm");
        let part = |range: std::ops::Range<usize>| written.get(range).unwrap_or("00");
        let watermark = self
            .viewer
            .watermark_template
            .replace("{hh}", part(0..2))
            .replace("{mm}", part(2..4));
        let purpose = text(&info["purposeData"]["purposeCd"]);
        let mut asked: Map<String, JsonValue> = Map::new();
        for (name, value) in [
            ("csNo", json!(field(case, "userCsNo"))),
            ("cortNm", json!(field(case, "cortNm"))),
            ("ofdocNm", json!(field(record, "ofdocNm"))),
            ("outputFileNm", json!(field(record, "docNm"))),
            ("wmTxt", json!(watermark)),
            ("purposeCd", json!(purpose.as_deref().unwrap_or("1"))),
            (
                "ecdocLst",
                json!([{
                    "cortCd": field(case, "cortCd"),
                    "ecdocId": field(record, "ecdocId"),
                    "ecdocDtlSeq": field(record, "ecdocDtlSeq"),
                }]),
            ),
        ] {
            asked.insert(name.to_owned(), value);
        }
        asked.extend(constant(&self.viewer.download_constants));
        let kept = [
            ("document_name", field(record, "docNm")),
            ("document_written_ymd", field(record, "kofileCrtrYmd")),
            ("document_written_hm", written.clone()),
        ];
        Some((
            json!({ self.viewer.download_request_object.as_str(): asked }),
            kept,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::court_auction::Court;

    fn row(bid_kind: &str, sale: &str, document: &str) -> JsonValue {
        json!({
            "cortOfcCd": "B999999", "csNo": "20990130099999", "dspslGdsSeq": 1,
            "realGdsProgStat": "1", "bidDvsCd": bid_kind, "dspslDxdyYmd": sale, "bidBgngYmd": "20991201",
            "orvParam": "opaque", "dspslGdsSpcfcEcdocId": document
        })
    }

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    #[test]
    fn only_a_missing_file_is_gone() {
        let gone = |code| says_gone(StatusCode::from_u16(code).unwrap());
        assert!(gone(404) && gone(410));
        assert!(![400, 401, 403, 408, 429, 500].into_iter().any(gone));
    }

    #[test]
    fn a_specification_opens_seven_days_before_its_sale() {
        let specs = Court::compiled().unwrap().sale_specifications;
        let offer = |bid_kind, sale, document| offered(&specs, &row(bid_kind, sale, document));
        let spec = offer("000331", "20991119", "DOC1").unwrap();
        assert_eq!(spec.opens_on, day("2099-11-12"));
        // A 기간입찰 opens before its bids start.
        let spec = offer("000332", "20991219", "DOC1").unwrap();
        assert_eq!(spec.opens_on, day("2099-11-24"));
        assert!(offer("000331", "20991119", "").is_none());
        let mut other = row("000331", "20991119", "DOC1");
        other["realGdsProgStat"] = json!("2");
        assert!(offered(&specs, &other).is_none());
    }

    #[test]
    fn a_version_is_asked_once_and_a_new_document_is_a_new_version() -> anyhow::Result<()> {
        let specs = Court::compiled()?.sale_specifications;
        let offer = |sale, document| offered(&specs, &row("000331", sale, document));
        let offers = [
            offer("20991119", "DOC1"),
            offer("20991119", "DOC2"),
            offer("20991119", "DOC2"),
            offer("20991230", "DOC3"),
        ];
        let offers: Vec<_> = offers.into_iter().flatten().collect();
        let mut seen = Seen::default();
        let at = "2099-11-12T00:00:00Z".parse()?;
        seen.give(&offers[0].version(), "stored", at);
        // DOC3 is not open yet.
        let owed = owed(offers, &seen, day("2099-11-13"));
        let owed: Vec<_> = owed.iter().map(|spec| spec.document_id.as_str()).collect();
        assert_eq!(owed, ["DOC2"]);
        Ok(())
    }

    #[test]
    fn the_download_names_no_one() {
        let specs = Court::compiled().unwrap().sale_specifications;
        let info = json!({
            "purposeData": {"purposeCd": "1"},
            "dma_csInf": {"userCsNo": "2099타경99999", "cortNm": "가상법원", "cortCd": "999999",
                          "rprsClmntNm": "홍길동"},
            "dlt_rcrd": [{"ecdocId": "DOC1", "ecdocDtlSeq": "1", "docNm": "매각물건명세서", "ofdocNm": "매각물건명세서",
                          "kofileCrtrYmd": "20991026", "kofileCrtrHm": "2359", "cnstrNm": "홍길동"}]
        });
        let (body, kept) = specs.download_body(&info, "DOC1").unwrap();
        assert!(!format!("{body}{kept:?}").contains("홍길동"));
        let asked = &body["dma_downloadOtpt"];
        assert_eq!(asked["wmTxt"], "개인정보유출주의 제출일시: 23:59");
        assert_eq!(asked["ecdocLst"][0]["ecdocId"], "DOC1");
    }

    #[test]
    fn the_log_step_sends_the_key_the_document_and_orv_param() {
        let specs = Court::compiled().unwrap().sale_specifications;
        let spec = offered(&specs, &row("000331", "20991119", "DOC1")).unwrap();
        let expected = json!({"dma_dspslGdsSpecLog": {
            "cortOfcCd": "B999999", "csNo": "20990130099999", "dspslGdsSeq": "1", "orvParam": "opaque",
            "dspslGdsSpcfcEcdocId": "DOC1", "cortAuctnMbrsId": "NONUSER", "docFlag": "1",
        }});
        assert_eq!(specs.log_body(&spec), expected);
    }
}
