//! A member's photo of their business registration certificate (사업자등록증), read once by Amazon Textract.
//!
//! It is read as it is uploaded: the business claim's fields come filled as the certificate writes them, and its
//! 업태·종목 are kept, which the tax office's API never returns.
//!
//! The photo is kept beside its member's data key ([`crate::vault::MemberKeys::keep`]), outside every database backup, and goes with
//! them when they are erased. What the certificate says is ruled here ([`read`]) from Textract's lines; the 대표's
//! birth date or resident number is never taken, and the text is not kept: only, for each field read, the box of the
//! line it was read from and that line's confidence ([`evidence`]), so staff see where on the photo it came from.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use anyhow::Context as _;
use async_trait::async_trait;
use aws_lc_rs::digest::{digest, SHA256};
use aws_sdk_textract::{
    operation::get_document_text_detection::GetDocumentTextDetectionError,
    primitives::Blob,
    types::{Block, BlockType, Document, DocumentLocation, Geometry, JobStatus, S3Object},
};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{header::CONTENT_TYPE, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::NaiveDate;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::business::{Asked, BusinessRegistry, Registered};
use crate::inbox::{list, no_member, unsigned};
use crate::staff::{failed, is_member, staff_subject};
use crate::vault::{MemberKeys, Vault};
use crate::{answer, audit, subject, uuid_parameter, AppState, Queries};

/// The most a photo may be: Textract's limit for one synchronous call.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
/// How long a staff member's link to a certificate's photo opens it.
const VIEW_SECONDS: u64 = 300;
/// What Textract reads in one call (a PDF of one page).
pub const MEDIA_TYPES: [&str; 3] = ["image/jpeg", "image/png", "application/pdf"];

/// Where a line is on its page: ratios of the page's width and height, from its upper-left corner (Textract
/// `BoundingBox`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Frame {
    /// From the page's left edge.
    pub left: f32,
    /// From the page's top edge.
    pub top: f32,
    /// Its width.
    pub width: f32,
    /// Its height.
    pub height: f32,
}

/// A line of text a reader found, where it is and how sure the reader is of it (0–100).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    /// What it reads.
    pub text: String,
    /// The reader's confidence, 0–100.
    pub confidence: f32,
    /// Its box.
    pub frame: Frame,
    /// Its page, from 1 (0 when the reader names none).
    pub page: u32,
}

impl AsRef<str> for Line {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

/// Reads the lines of text in a document.
#[async_trait]
pub trait TextReader: Send + Sync {
    /// The lines of `document`, top to bottom; `None` when the reader refuses it (not a document it can read).
    async fn lines(&self, document: &[u8]) -> anyhow::Result<Option<Vec<Line>>>;
    /// Starts reading the stored object `key` of `bucket`, a document of several pages (a title deed): the job's id,
    /// or `None` when the reader refuses it.
    async fn start(&self, _bucket: &str, _key: &str) -> anyhow::Result<Option<String>> {
        anyhow::bail!("this reader reads no stored document")
    }
    /// Where the job `job` is.
    async fn job(&self, _job: &str) -> anyhow::Result<Job> {
        anyhow::bail!("this reader reads no stored document")
    }
}

/// Where a reading of a stored document is.
#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    /// Still reading.
    Running,
    /// Read nothing, and why (the reader's word: `failed`, `job_gone`).
    Refused(&'static str),
    /// Its lines, page by page, top to bottom.
    Read(Vec<Line>),
}

/// The lines among Textract's blocks.
fn lines_of(blocks: &[Block]) -> Vec<Line> {
    blocks
        .iter()
        .filter(|block| block.block_type() == Some(&BlockType::Line))
        .filter_map(|block| {
            Some(Line {
                text: block.text()?.to_owned(),
                confidence: block.confidence().unwrap_or_default(),
                frame: block
                    .geometry()
                    .and_then(Geometry::bounding_box)
                    .map(|frame| Frame {
                        left: frame.left(),
                        top: frame.top(),
                        width: frame.width(),
                        height: frame.height(),
                    })
                    .unwrap_or_default(),
                page: block
                    .page()
                    .and_then(|page| u32::try_from(page).ok())
                    .unwrap_or(1),
            })
        })
        .collect()
}

/// Amazon Textract's `DetectDocumentText`, with the task's credentials.
pub struct Textract(aws_sdk_textract::Client);

impl Textract {
    /// Textract in the task's region.
    pub async fn new() -> Self {
        let config = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
        Self(aws_sdk_textract::Client::new(&config))
    }
}

#[async_trait]
impl TextReader for Textract {
    async fn lines(&self, document: &[u8]) -> anyhow::Result<Option<Vec<Line>>> {
        let sent = self
            .0
            .detect_document_text()
            .document(Document::builder().bytes(Blob::new(document)).build())
            .send()
            .await;
        let read = match sent {
            Ok(read) => read,
            Err(error)
                if error.as_service_error().is_some_and(|refused| {
                    refused.is_bad_document_exception()
                        || refused.is_unsupported_document_exception()
                        || refused.is_document_too_large_exception()
                        || refused.is_invalid_parameter_exception()
                }) =>
            {
                return Ok(None);
            }
            Err(error) => {
                return Err(anyhow::Error::new(error).context("Textract did not read a certificate"))
            }
        };
        Ok(Some(lines_of(read.blocks())))
    }

    async fn start(&self, bucket: &str, key: &str) -> anyhow::Result<Option<String>> {
        let location = DocumentLocation::builder()
            .s3_object(S3Object::builder().bucket(bucket).name(key).build())
            .build();
        match self
            .0
            .start_document_text_detection()
            .document_location(location)
            .send()
            .await
        {
            Ok(started) => Ok(started.job_id().map(str::to_owned)),
            Err(error)
                if error.as_service_error().is_some_and(|refused| {
                    refused.is_bad_document_exception()
                        || refused.is_unsupported_document_exception()
                        || refused.is_document_too_large_exception()
                        || refused.is_invalid_parameter_exception()
                }) =>
            {
                Ok(None)
            }
            Err(error) => {
                Err(anyhow::Error::new(error).context("Textract did not start reading a document"))
            }
        }
    }

    async fn job(&self, job: &str) -> anyhow::Result<Job> {
        let mut lines = Vec::new();
        let mut next: Option<String> = None;
        loop {
            let sent = self
                .0
                .get_document_text_detection()
                .job_id(job)
                .set_next_token(next.take())
                .send()
                .await;
            let page = match sent {
                Ok(page) => page,
                // A job's result is kept seven days.
                Err(error)
                    if error.as_service_error().is_some_and(
                        GetDocumentTextDetectionError::is_invalid_job_id_exception,
                    ) =>
                {
                    return Ok(Job::Refused("job_gone"))
                }
                Err(error) => {
                    return Err(anyhow::Error::new(error)
                        .context("Textract did not say how a reading went"))
                }
            };
            match page.job_status() {
                Some(JobStatus::InProgress) => return Ok(Job::Running),
                Some(JobStatus::Succeeded | JobStatus::PartialSuccess) => {}
                _ => return Ok(Job::Refused("failed")),
            }
            lines.extend(lines_of(page.blocks()));
            match page.next_token() {
                Some(token) => next = Some(token.to_owned()),
                None => return Ok(Job::Read(lines)),
            }
        }
    }
}

/// What a certificate says, as far as the rules read it.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Reading {
    /// 등록번호, ten digits.
    pub business_no: Option<String>,
    /// 상호 or 법인명(단체명).
    pub trade_name: Option<String>,
    /// 개업연월일.
    pub start_date: Option<NaiveDate>,
    /// 사업장 소재지.
    pub address: Option<String>,
    /// 업태.
    pub sectors: Vec<String>,
    /// 종목.
    pub items: Vec<String>,
    /// Which line each value was read from, in the order read.
    #[serde(skip)]
    pub traced: Vec<Traced>,
}

/// A value read and the line it was read from.
#[derive(Debug, PartialEq, Eq)]
pub struct Traced {
    /// Its field: `business_no`, `trade_name`, `start_date`, `address`, `sectors` or `items`.
    pub field: &'static str,
    /// The line's place among the lines read.
    pub line: usize,
    /// The value as kept (a date as `YYYY-MM-DD`).
    pub text: String,
}

/// The value after `label` at the start of `line`, its letters spaced or not (`상 호 : X`), or `None` when the line
/// starts with no such label. An empty value is `Some("")`: the value is on the next line.
fn labelled(line: &str, label: &str) -> Option<String> {
    let mut wanted = label.chars().peekable();
    let mut rest = line.char_indices();
    let mut end = 0;
    while wanted.peek().is_some() {
        let (at, found) = rest.next()?;
        if found.is_whitespace() {
            continue;
        }
        if Some(found) != wanted.next() {
            return None;
        }
        end = at + found.len_utf8();
    }
    Some(
        line[end..]
            .trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '：')
            .trim()
            .to_owned(),
    )
}

/// The value of the first line led by one of `labels`, or of the line after it when it holds none, and the line it is
/// on; `None` past `longest` characters (no certificate's value is that long: a misread).
fn field(lines: &[Line], labels: &[&str], longest: usize) -> Option<(String, usize)> {
    let (value, at) = lines.iter().enumerate().find_map(|(at, line)| {
        let value = labels
            .iter()
            .find_map(|label| labelled(line.as_ref(), label))?;
        Some(if value.is_empty() {
            (lines.get(at + 1)?.as_ref().trim().to_owned(), at + 1)
        } else {
            (value, at)
        })
    })?;
    (!value.is_empty() && value.chars().count() <= longest).then_some((value, at))
}

/// The most characters a certificate's address has; past it, a misread.
const LONGEST_ADDRESS: usize = 300;

/// The labels a certificate leads a line with: such a line goes on with no value above it.
const LABELS: [&str; 15] = [
    "등록번호",
    "상호",
    "법인명",
    "대표자",
    "개업연월일",
    "생년월일",
    "법인등록번호",
    "사업장소재지",
    "본점소재지",
    "사업의종류",
    "업태",
    "종목",
    "발급사유",
    "공동사업자",
    "사업자단위",
];

/// The lines the value on line `at` wraps onto, by where they are on the photo.
///
/// Each is on the next row, starts under the value (past the label, when the line above holds one) and leads with no
/// label. None for a reader that gives no boxes.
fn wrapped(lines: &[Line], at: usize) -> Vec<usize> {
    let labels = |line: &Line| {
        LABELS
            .iter()
            .any(|label| labelled(&line.text, label).is_some())
    };
    let mut found = Vec::new();
    let Some(mut above) = lines.get(at) else {
        return found;
    };
    for (next, line) in lines.iter().enumerate().skip(at + 1) {
        let (over, under) = (&above.frame, &line.frame);
        let indent = if labels(above) {
            over.height
        } else {
            -over.height
        };
        let down = under.top - over.top;
        if line.page == above.page
            && down > over.height / 2.0
            && down < over.height * 2.5
            && under.left > over.left + indent
            && under.left < over.left + over.width
            && !labels(line)
        {
            found.push(next);
            above = line;
        }
    }
    found
}

/// What `lines`, a certificate's text top to bottom, say.
#[must_use]
pub fn read(lines: &[Line]) -> Reading {
    // Literal patterns, which the tests below compile.
    let (Ok(number), Ok(date), Ok(sector), Ok(item)) = (
        Regex::new(r"(\d{3})\s*-\s*(\d{2})\s*-\s*(\d{5})"),
        Regex::new(r"(\d{4})\s*년\s*(\d{1,2})\s*월\s*(\d{1,2})\s*일"),
        Regex::new(r"업\s*태\s*:?\s*(.*?)\s*(?:종\s*목\s*:?\s*(.*))?$"),
        Regex::new(r"^\s*종\s*목\s*:?\s*(.+)$"),
    ) else {
        return Reading::default();
    };
    let mut traced = Vec::new();
    let mut trace = |field, line, text: &str| {
        traced.push(Traced {
            field,
            line,
            text: text.to_owned(),
        });
    };
    let business_no = lines.iter().enumerate().find_map(|(at, line)| {
        let found = number.captures(line.as_ref())?;
        Some((format!("{}{}{}", &found[1], &found[2], &found[3]), at))
    });
    let trade_name = field(lines, &["상호", "법인명(단체명)", "법인명"], 200);
    let start_date = field(lines, &["개업연월일"], 40).and_then(|(value, at)| {
        let date = date.captures(&value)?;
        let date = NaiveDate::from_ymd_opt(
            date[1].parse().ok()?,
            date[2].parse().ok()?,
            date[3].parse().ok()?,
        )?;
        Some((date, at))
    });
    let address = field(lines, &["사업장소재지"], LONGEST_ADDRESS).map(|(first, at)| {
        let (mut address, mut doubtful) = (first, at);
        for next in wrapped(lines, at) {
            let longer = format!("{address} {}", lines[next].text.trim());
            if longer.chars().count() > LONGEST_ADDRESS {
                break;
            }
            address = longer;
            // Traced to its least sure line, which the member is asked to check.
            if lines[next].confidence < lines[doubtful].confidence {
                doubtful = next;
            }
        }
        (address, doubtful)
    });
    for (name, value) in [
        ("business_no", &business_no),
        ("trade_name", &trade_name),
        ("address", &address),
    ] {
        if let Some((text, at)) = value {
            trace(name, *at, text);
        }
    }
    if let Some((date, at)) = start_date {
        trace("start_date", at, &date.to_string());
    }
    let (mut sectors, mut items) = (Vec::new(), Vec::new());
    for (at, line) in lines.iter().enumerate() {
        let mut kind = |field, kinds: &mut Vec<String>, value: &str, wraps: bool| {
            let below = if wraps {
                wrapped(lines, at)
            } else {
                Vec::new()
            };
            let below = below
                .into_iter()
                .map(|next| (next, lines[next].text.trim()));
            for (at, value) in std::iter::once((at, value.trim())).chain(below) {
                if !value.is_empty() {
                    trace(field, at, value);
                    kinds.push(value.to_owned());
                }
            }
        };
        if let Some(found) = sector.captures(line.as_ref()) {
            // A line that holds both does not say which of them a line below it goes on with.
            if let Some(value) = found.get(1) {
                kind(
                    "sectors",
                    &mut sectors,
                    value.as_str(),
                    found.get(2).is_none(),
                );
            }
            if let Some(value) = found.get(2) {
                kind("items", &mut items, value.as_str(), false);
            }
        } else if let Some(found) = item.captures(line.as_ref()) {
            kind("items", &mut items, &found[1], true);
        }
    }
    Reading {
        business_no: business_no.map(|(value, _)| value),
        trade_name: trade_name.map(|(value, _)| value),
        start_date: start_date.map(|(date, _)| date),
        address: address.map(|(value, _)| value),
        sectors,
        items,
        traced,
    }
}

/// Where on the photo each value of `reading` was read (`CertificateEvidence` of the member contract).
///
/// Its field, the value as kept, and the box and confidence of the line of `lines` it came from; nothing else of the
/// text.
#[must_use]
pub fn evidence(lines: &[Line], reading: &Reading) -> Value {
    reading
        .traced
        .iter()
        .filter_map(|traced| {
            let line = lines.get(traced.line)?;
            Some(json!({
                "field": traced.field,
                "text": traced.text,
                "confidence": line.confidence,
                "left": line.frame.left,
                "top": line.frame.top,
                "width": line.frame.width,
                "height": line.frame.height,
            }))
        })
        .collect()
}

/// The fields whose value (the first, of 업태·종목: the claim's) was read from a line below `floor` confidence
/// (`x-member.certificates.confidence_floor`): the member is asked to check them against the photo.
#[must_use]
pub fn unsure(lines: &[Line], reading: &Reading, floor: f32) -> Vec<&'static str> {
    let (mut seen, mut fields) = (Vec::new(), Vec::new());
    for traced in &reading.traced {
        if seen.contains(&traced.field) {
            continue;
        }
        seen.push(traced.field);
        if lines
            .get(traced.line)
            .is_some_and(|line| line.confidence < floor)
        {
            fields.push(traced.field);
        }
    }
    fields
}

/// The 대표 names the certificate writes, each without spaces (Textract may space a name's letters; `외 1명` left
/// out): only compared with the member's verified name, never kept.
fn representatives(lines: &[Line]) -> Vec<String> {
    let Some((value, _)) = field(lines, &["대표자"], 40) else {
        return Vec::new();
    };
    let named = value.split(" 외").next().unwrap_or_default();
    named
        .split([',', '·', '/', '('])
        .map(|name| {
            name.chars()
                .filter(|c| !c.is_whitespace() && *c != ')')
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// Why a certificate read no number: Textract found no text, or no 등록번호 in it.
const fn unread_reason<T>(lines: &[T], reading: &Reading) -> Option<&'static str> {
    match (lines.is_empty(), &reading.business_no) {
        (true, _) => Some("no_text"),
        (false, None) => Some("no_number"),
        (false, Some(_)) => None,
    }
}

/// `POST /v1/members/me/business-certificates`: the caller's photo of their registration certificate (the body, as
/// its `Content-Type`), kept and read once; `201` with what it says (`BusinessCertificate`).
pub async fn upload(State(state): State<AppState>, headers: HeaderMap, photo: Bytes) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    let media_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        .and_then(|value| {
            MEDIA_TYPES
                .iter()
                .find(|known| known.eq_ignore_ascii_case(value))
        });
    let Some(media_type) = media_type else {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    };
    if photo.is_empty() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "result": "empty" })),
        )
            .into_response();
    }
    let member_id = match state.queries.member_ref(&state.pool, &subject).await {
        Ok(Some((member_id, _))) => member_id,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => return failed("the member read", &error),
    };
    match take_a_read(&state, member_id).await {
        Ok(true) => {}
        Ok(false) => return StatusCode::TOO_MANY_REQUESTS.into_response(),
        Err(error) => return failed("the day's certificates read", &error.into()),
    }
    let lines = match state.reader.lines(&photo).await {
        Ok(Some(lines)) => lines,
        Ok(None) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "result": "unreadable" })),
            )
                .into_response()
        }
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "a certificate was not read");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let reading = read(&lines);
    let reason = unread_reason(&lines, &reading);
    let unsure = unsure(&lines, &reading, state.queries.certificate_confidence_floor);
    let evidence = evidence(&lines, &reading);
    drop(lines);
    match keep(
        &state, member_id, media_type, photo, &reading, reason, &evidence,
    )
    .await
    {
        Ok(mut certificate) => {
            certificate["unsure"] = json!(unsure);
            (StatusCode::CREATED, Json(certificate)).into_response()
        }
        Err(error) => failed("a certificate's keeping", &error),
    }
}

/// Takes one of `member_id`'s `x-member.certificates.per_day` reads of the last day, or `false` when none is left:
/// each read is paid, so it is taken before the read, whatever comes of it, one member's at a time.
async fn take_a_read(state: &AppState, member_id: Uuid) -> sqlx::Result<bool> {
    let mut tx = state.pool.begin().await?;
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('business_certificate:' || $1::text, 0))",
    )
    .bind(member_id)
    .execute(&mut *tx)
    .await?;
    let today: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM member.business_certificate_attempt \
         WHERE member_id = $1 AND attempted_at > now() - interval '1 day'",
    )
    .bind(member_id)
    .fetch_one(&mut *tx)
    .await?;
    if today >= state.queries.certificates_per_day {
        return Ok(false);
    }
    sqlx::query("INSERT INTO member.business_certificate_attempt (member_id) VALUES ($1)")
        .bind(member_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

/// Keeps `photo` and what was read in it as `member_id`'s certificate: the certificate as `BusinessCertificate`.
async fn keep(
    state: &AppState,
    member_id: Uuid,
    media_type: &str,
    photo: Bytes,
    reading: &Reading,
    reason: Option<&str>,
    evidence: &Value,
) -> anyhow::Result<Value> {
    let certificate_id = Uuid::now_v7();
    let sha256 = digest(&SHA256, &photo)
        .as_ref()
        .iter()
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        });
    let bytes = i32::try_from(photo.len()).context("a photo past i32")?;
    let mut tx = state.pool.begin().await?;
    let object = format!("certificates/{certificate_id}");
    sqlx::query(
        "INSERT INTO member.business_certificate (certificate_id, member_id, object_key, sha256, media_type, bytes, \
         business_no, unread_reason, trade_name, start_date, address, sectors, items, evidence) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
    )
    .bind(certificate_id)
    .bind(member_id)
    .bind(&object)
    .bind(&sha256)
    .bind(media_type)
    .bind(bytes)
    .bind(&reading.business_no)
    .bind(reason)
    .bind(&reading.trade_name)
    .bind(reading.start_date)
    .bind(&reading.address)
    .bind(&reading.sectors)
    .bind(&reading.items)
    .bind(evidence)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        "business.certificate",
        &format!("member:{member_id}"),
        &member_id.to_string(),
        &json!({ "certificate_id": certificate_id }),
    )
    .await?;
    // The row waits for the photo: a photo not kept leaves no row. A photo whose row then fails stays until its member
    // is erased, which deletes every object under them (MemberKeys::shred).
    state
        .files
        .keep(member_id, &object, photo.into(), media_type)
        .await?;
    tx.commit().await?;
    let mut certificate = serde_json::to_value(reading)?;
    certificate["certificate_id"] = json!(certificate_id);
    certificate["unread_reason"] = json!(reason);
    Ok(certificate)
}

/// `GET /v1/staff/members/{member_id}/business-certificates`: the member's certificates for staff.
///
/// The newest first, each with a link that opens its photo for [`VIEW_SECONDS`] (`StaffBusinessCertificate`); each look
/// is audited.
pub async fn staff_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<Uuid>,
) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    match state
        .queries
        .staff_certificates(&state.pool, state.files.as_ref(), &staff, member_id)
        .await
    {
        Ok(Some(certificates)) => Json(certificates).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed("a member's certificates", &error),
    }
}

impl Queries {
    /// `member_id`'s certificates as `staff` see them, the newest first, each with a link to its photo; `None` when they
    /// are no member now. The look is audited, with the certificates it showed.
    ///
    /// # Errors
    /// The store cannot be read or written, or a link cannot be signed.
    pub async fn staff_certificates(
        &self,
        pool: &PgPool,
        files: &dyn MemberKeys,
        staff: &str,
        member_id: Uuid,
    ) -> anyhow::Result<Option<Vec<Value>>> {
        let mut tx = pool.begin().await?;
        if !is_member(&mut tx, member_id).await? {
            return Ok(None);
        }
        let rows: Vec<(String, Value)> = sqlx::query_as(
            "SELECT object_key, jsonb_build_object('certificate_id', certificate_id, \
             'business_no', business_no, 'unread_reason', unread_reason, 'trade_name', trade_name, \
             'start_date', start_date, 'address', address, 'sectors', to_jsonb(sectors), \
             'items', to_jsonb(items), 'evidence', evidence, 'media_type', media_type, \
             'recorded_at', recorded_at) \
             FROM member.business_certificate WHERE member_id = $1 \
             ORDER BY recorded_at DESC, certificate_id DESC LIMIT 20",
        )
        .bind(member_id)
        .fetch_all(&mut *tx)
        .await?;
        let lasts = std::time::Duration::from_secs(VIEW_SECONDS);
        let expires_at = chrono::Utc::now() + lasts;
        let mut certificates = Vec::with_capacity(rows.len());
        for (object, mut certificate) in rows {
            certificate["url"] = json!(files.view_url(member_id, &object, lasts).await?);
            certificate["url_expires_at"] = json!(expires_at);
            certificates.push(certificate);
        }
        let shown: Vec<&Value> = certificates.iter().map(|c| &c["certificate_id"]).collect();
        audit(
            &mut tx,
            "staff.certificate_view",
            &format!("staff:{staff}"),
            &member_id.to_string(),
            &json!({ "certificate_ids": shown }),
        )
        .await?;
        tx.commit().await?;
        Ok(Some(certificates))
    }
}

/// What reading the old Gongzzang's certificates came to: counts alone.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct ImportedReading {
    /// Certificates sent to Textract (one paid page each).
    pub read: u64,
    /// Of them, those whose 등록번호 was read.
    pub business_no: u64,
    /// Those whose 개업연월일 was read.
    pub start_date: u64,
    /// Those whose 대표자 was read.
    pub name: u64,
    /// Those the tax office's 진위확인 found as read (01).
    pub valid: u64,
    /// Business memberships raised from the import's to the tax office's (`verified_by` nts).
    pub verified: u64,
    /// Certificates whose membership stays as the import left it, by why.
    pub not_verified: BTreeMap<String, u64>,
}

/// Reads each certificate the old Gongzzang's import kept and nobody has read, once.
///
/// Of members who have not left; what it says is a new row beside the unread one (the table is append-only). Owner
/// 2026-12-21: when the tax office
/// finds its number, opening date and 대표 (01) for a business the member holds by the import, the membership is
/// raised to the tax office's, asked with the member's own verified name, which the certificate must name as its 대표;
/// otherwise it stays as it is, and nobody is asked to verify again.
///
/// # Errors
/// The store cannot be read or written, or a photo cannot be read. Textract down stops the reading (counted).
pub async fn read_imported(
    pool: &PgPool,
    vault: &dyn Vault,
    files: &dyn MemberKeys,
    reader: &dyn TextReader,
    registry: &dyn BusinessRegistry,
) -> anyhow::Result<ImportedReading> {
    let waiting: Vec<(Uuid, String, String, String, i32)> = sqlx::query_as(
        "SELECT c.member_id, c.object_key, c.sha256, c.media_type, c.bytes FROM member.business_certificate c \
         JOIN member.member_current v ON v.member_id = c.member_id AND v.left_at IS NULL \
         WHERE c.source = 'gongzzang-import' AND c.unread_reason = 'not_read' AND NOT EXISTS \
         (SELECT FROM member.business_certificate r WHERE r.member_id = c.member_id \
          AND r.object_key = c.object_key AND r.unread_reason IS DISTINCT FROM 'not_read') \
         ORDER BY c.recorded_at, c.certificate_id",
    )
    .fetch_all(pool)
    .await?;
    let mut report = ImportedReading::default();
    for (member_id, object, sha256, media_type, bytes) in waiting {
        let photo = files.object(member_id, &object).await?;
        let lines = match reader.lines(&photo).await {
            Ok(lines) => lines,
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "an imported certificate was not read"
                );
                *report
                    .not_verified
                    .entry("reader_unavailable".to_owned())
                    .or_default() += 1;
                break;
            }
        };
        report.read += 1;
        let (reading, reason, names, evidence) = lines.map_or_else(
            || {
                (
                    Reading::default(),
                    Some("unreadable"),
                    Vec::new(),
                    json!([]),
                )
            },
            |lines| {
                let reading = read(&lines);
                let reason = unread_reason(&lines, &reading);
                let evidence = evidence(&lines, &reading);
                (reading, reason, representatives(&lines), evidence)
            },
        );
        report.business_no += u64::from(reading.business_no.is_some());
        report.start_date += u64::from(reading.start_date.is_some());
        report.name += u64::from(!names.is_empty());
        let mut tx = pool.begin().await?;
        sqlx::query(
            "INSERT INTO member.business_certificate (certificate_id, member_id, object_key, sha256, media_type, \
             bytes, business_no, unread_reason, trade_name, start_date, address, sectors, items, evidence, source) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, 'gongzzang-import')",
        )
        .bind(Uuid::now_v7())
        .bind(member_id)
        .bind(&object)
        .bind(&sha256)
        .bind(&media_type)
        .bind(bytes)
        .bind(&reading.business_no)
        .bind(reason)
        .bind(&reading.trade_name)
        .bind(reading.start_date)
        .bind(&reading.address)
        .bind(&reading.sectors)
        .bind(&reading.items)
        .bind(&evidence)
        .execute(&mut *tx)
        .await?;
        crate::import::audit(
            &mut tx,
            member_id,
            "modify",
            &json!({ "certificate_read": true }),
        )
        .await?;
        tx.commit().await?;
        if let Err(why) = raise(
            pool,
            vault,
            registry,
            member_id,
            &reading,
            &names,
            &mut report,
        )
        .await?
        {
            *report.not_verified.entry(why.to_owned()).or_default() += 1;
        }
    }
    Ok(report)
}

/// Raises `member_id`'s imported membership of the business `reading` names to the tax office's when the certificate
/// names the member's verified name among its 대표 (`names`) and the tax office finds the number, opening date and that
/// name (01), unless another member represents the business by a check of its own; otherwise why not.
async fn raise(
    pool: &PgPool,
    vault: &dyn Vault,
    registry: &dyn BusinessRegistry,
    member_id: Uuid,
    reading: &Reading,
    names: &[String],
    report: &mut ImportedReading,
) -> anyhow::Result<Result<(), &'static str>> {
    let Some(business_no) = reading.business_no.as_deref() else {
        return Ok(Err("no_number"));
    };
    let Some(start_date) = reading.start_date else {
        return Ok(Err("no_start_date"));
    };
    if names.is_empty() {
        return Ok(Err("no_name"));
    }
    let held: Option<(Uuid, i32)> = sqlx::query_as(
        "SELECT s.business_id, s.version FROM member.business_membership_current s \
         JOIN member.business b USING (business_id) \
         WHERE b.business_no = $1 AND s.member_id = $2 AND s.active AND s.verified_by = 'gongzzang-import'",
    )
    .bind(business_no)
    .bind(member_id)
    .fetch_optional(pool)
    .await?;
    let Some((business_id, version)) = held else {
        return Ok(Err("not_an_imported_business"));
    };
    let Some(verified) = verified_name(pool, vault, member_id).await? else {
        return Ok(Err("no_identity"));
    };
    let verified = verified.as_str();
    let key: String = verified.chars().filter(|c| !c.is_whitespace()).collect();
    if !names.contains(&key) {
        return Ok(Err("not_the_representative"));
    }
    let asked = Asked {
        business_no,
        start_date,
        name: verified,
        trade_name: "",
        address: "",
        sector: "",
        item: "",
        corp_no: "",
    };
    match registry.validate(&asked).await {
        Ok(Registered::Open | Registered::Suspended) => report.valid += 1,
        Ok(Registered::Closed) => {
            report.valid += 1;
            return Ok(Err("closed"));
        }
        Ok(Registered::NoMatch) => return Ok(Err("tax_office_02")),
        Err(error) => {
            tracing::warn!(
                error = format!("{error:#}"),
                "the tax office could not be asked of an imported certificate"
            );
            return Ok(Err("tax_office_unavailable"));
        }
    }
    let mut tx = pool.begin().await?;
    // A member who represents it by the tax office's or staff's check keeps it: this is no claim to take its place.
    if crate::business::represented_by_another(&mut tx, business_no, member_id).await? {
        return Ok(Err("represented_by_another"));
    }
    sqlx::query(
        "INSERT INTO member.business_membership_version (business_id, member_id, version, active, verified_by) \
         VALUES ($1, $2, $3, true, 'nts')",
    )
    .bind(business_id)
    .bind(member_id)
    .bind(version + 1)
    .execute(&mut *tx)
    .await?;
    crate::import::audit(
        &mut tx,
        member_id,
        "modify",
        &json!({ "business_id": business_id, "verified_by": "nts" }),
    )
    .await?;
    tx.commit().await?;
    report.verified += 1;
    Ok(Ok(()))
}

/// The `OpenAPI` paths of a member's certificate.
#[must_use]
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let photo = json!({ "schema": { "type": "string", "format": "binary" } });
    let Value::Object(paths) = json!({
        "/v1/members/me/business-certificates": {
            "post": {
                "operationId": "uploadBusinessCertificate",
                "summary": "사업자등록증 사진(JPEG·PNG, 또는 한 쪽짜리 PDF, 10MB 까지)을 올리면 한 번 읽어 등록번호·상호·개업일·사업장 주소·업태·종목을 답한다. 사업자 인증 신청 칸을 채우는 데 쓴다(신청은 POST /v1/members/me/businesses). 사진은 회원과 함께 지워진다.",
                "security": [{ "memberToken": [] }],
                "requestBody": {
                    "required": true,
                    "content": { "image/jpeg": photo, "image/png": photo, "application/pdf": photo }
                },
                "responses": {
                    "201": answer("올린 등록증과 읽은 것(못 읽었으면 unread_reason).", "BusinessCertificate"),
                    "401": unsigned(),
                    "404": no_member(),
                    "413": { "description": "10MB 를 넘는다." },
                    "415": { "description": "JPEG·PNG·PDF 가 아니다." },
                    "429": { "description": "지난 하루 읽기가 x-member.certificates.per_day 에 닿았다(못 읽은 것도 센다, 한 장마다 유료 읽기)." },
                    "422": { "description": "result empty 빈 본문, unreadable 읽을 수 없는 문서(여러 쪽 PDF·암호 PDF·깨진 파일). 아무것도 남기지 않는다." },
                    "503": { "description": "로그인 토큰의 서명 키를 읽지 못했거나 문서 읽기(Textract)에 닿지 못했다. 아무것도 남기지 않는다." }
                }
            }
        },
        "/v1/staff/members/{member_id}/business-certificates": {
            "get": {
                "operationId": "staffMemberBusinessCertificates",
                "summary": "직원이 회원이 올린 사업자등록증을 본다: 최신 20장, 각 사진을 5분 동안 여는 서명 링크와 읽은 것. 볼 때마다 감사한다.",
                "security": [{ "staffToken": [] }],
                "parameters": [uuid_parameter("member_id")],
                "responses": {
                    "200": list("그 회원의 등록증들, 최신 것 먼저.", "StaffBusinessCertificate"),
                    "401": { "description": "직원 토큰이 없거나 검증되지 않았다." },
                    "403": { "description": "직원 토큰에 사무소 확인 역할(x-member.office_staff)이 없다." },
                    "404": { "description": "그런 회원이 없거나 탈퇴했다." },
                    "503": { "description": "직원 토큰 검증이 설정되지 않았거나 서명 키를 읽지 못했다." }
                }
            }
        }
    }) else {
        unreachable!("an object literal")
    };
    paths
}

/// The name `member_id`'s identity verification returned; none when they have none (a name they gave themselves is
/// no verified name).
///
/// # Errors
/// A read fails, or their key is gone.
async fn verified_name(
    pool: &PgPool,
    vault: &dyn Vault,
    member_id: Uuid,
) -> anyhow::Result<Option<String>> {
    let contact: Option<(Uuid, Option<Vec<u8>>, bool)> = sqlx::query_as(
        "SELECT c.contact_id, c.name, EXISTS (SELECT FROM member.identity_verification i WHERE i.member_id = v.member_id) \
         FROM member.member_current v JOIN member.contact_current c ON c.contact_id = v.contact_id \
         WHERE v.member_id = $1",
    )
    .bind(member_id)
    .fetch_optional(pool)
    .await?;
    let Some((contact_id, Some(sealed), true)) = contact else {
        return Ok(None);
    };
    let [name, _, _] = vault
        .open(member_id, contact_id, [Some(&sealed), None, None])
        .await?;
    Ok(name.map(|name| name.trim().to_owned()))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{
        evidence, labelled, read, representatives, unread_reason, unsure, Frame, Line, Reading,
        Traced,
    };

    fn lines(text: &str) -> Vec<Line> {
        text.lines()
            .map(|text| Line {
                text: text.to_owned(),
                ..Line::default()
            })
            .collect()
    }

    /// A line 0.02 high at `left`, `top`, `width` wide.
    fn placed(text: &str, (left, top, width): (f32, f32, f32), confidence: f32) -> Line {
        Line {
            text: text.to_owned(),
            confidence,
            frame: Frame {
                left,
                top,
                width,
                height: 0.02,
            },
            page: 1,
        }
    }

    #[test]
    fn a_value_goes_on_with_the_lines_right_under_it_alone() {
        let lines = [
            placed(
                "사업장 소재지 : 예시도 예시시 예시구 예시대로 100,",
                (0.1, 0.40, 0.7),
                99.0,
            ),
            placed("5층 501호(예시동, 예시빌딩)", (0.28, 0.43, 0.4), 80.0),
            placed(
                "본 점 소 재 지 : 예시도 예시시 예시로 1",
                (0.1, 0.46, 0.6),
                99.0,
            ),
            placed("사업의 종류 :", (0.1, 0.49, 0.1), 99.0),
            placed("업태 제조업", (0.28, 0.49, 0.2), 99.0),
            placed("종목 금속가공", (0.55, 0.49, 0.2), 99.0),
            placed("도매 및 소매업", (0.32, 0.52, 0.15), 99.0),
            placed("기계부품", (0.60, 0.52, 0.1), 99.0),
            placed("발 급 사 유 : 정정", (0.1, 0.58, 0.3), 99.0),
            placed("2020 년 01 월 09 일", (0.35, 0.70, 0.3), 99.0),
        ];
        let reading = read(&lines);
        assert_eq!(
            reading.address.as_deref(),
            Some("예시도 예시시 예시구 예시대로 100, 5층 501호(예시동, 예시빌딩)")
        );
        assert_eq!(reading.sectors, ["제조업", "도매 및 소매업"]);
        assert_eq!(reading.items, ["금속가공", "기계부품"]);
        // The wrapped line's doubt is the address's.
        assert_eq!(unsure(&lines, &reading, 90.0), ["address"]);
    }

    #[test]
    fn a_label_is_read_spaced_or_not() {
        assert_eq!(
            labelled("상 호 : 가나 상회", "상호").as_deref(),
            Some("가나 상회")
        );
        assert_eq!(labelled("상호:가나", "상호").as_deref(), Some("가나"));
        assert_eq!(labelled("상 호", "상호").as_deref(), Some(""));
        assert_eq!(labelled("대 표 자 : 홍길동", "상호"), None);
    }

    #[test]
    fn the_representatives_are_read_spaced_and_each_alone() {
        assert_eq!(representatives(&lines("대 표 자 : 김 예 시")), ["김예시"]);
        assert_eq!(
            representatives(&lines("대표자 : 김예시 외 1명")),
            ["김예시"]
        );
        assert_eq!(
            representatives(&lines("대 표 자 : 김예시, 이예시")),
            ["김예시", "이예시"]
        );
        assert_eq!(representatives(&lines("대 표 자 :\n김예시")), ["김예시"]);
        assert!(representatives(&lines("상 호 : 예시 금속")).is_empty());
    }

    // A synthetic certificate as Textract's lines (no real business).
    #[test]
    fn an_individual_certificate_reads_its_fields_and_not_the_birth_date() {
        let text = lines(
            "사 업 자 등 록 증\n( 일반과세자 )\n등록번호 : 000-00-00000\n상 호 : 예시 금속\n대 표 자 : 김예시\n\
             개 업 연 월 일 : 2015 년 03 월 02 일\n생 년 월 일 : 1980 년 01 월 01 일\n\
             사업장 소재지 : 예시도 예시시 예시로 1, 2동 3층 401호\n사 업 의 종 류 : 업태 제조업 종목 금속가공\n\
             발 급 사 유 : 신규\n2015 년 03 월 05 일\n예시세무서장",
        );
        let reading = read(&text);
        assert_eq!(
            reading,
            Reading {
                business_no: Some("0000000000".to_owned()),
                trade_name: Some("예시 금속".to_owned()),
                start_date: NaiveDate::from_ymd_opt(2015, 3, 2),
                address: Some("예시도 예시시 예시로 1, 2동 3층 401호".to_owned()),
                sectors: vec!["제조업".to_owned()],
                items: vec!["금속가공".to_owned()],
                traced: [
                    ("business_no", 2, "0000000000"),
                    ("trade_name", 3, "예시 금속"),
                    ("address", 7, "예시도 예시시 예시로 1, 2동 3층 401호"),
                    ("start_date", 5, "2015-03-02"),
                    ("sectors", 8, "제조업"),
                    ("items", 8, "금속가공"),
                ]
                .into_iter()
                .map(|(field, line, text)| Traced {
                    field,
                    line,
                    text: text.to_owned()
                })
                .collect(),
            }
        );
        assert_eq!(unread_reason(&text, &reading), None);
    }

    #[test]
    fn each_field_keeps_its_lines_box_and_confidence_and_a_doubtful_one_is_the_members_to_check() {
        let at = |text: &str, confidence: f32, top: f32| Line {
            text: text.to_owned(),
            confidence,
            frame: Frame {
                left: 0.1,
                top,
                width: 0.5,
                height: 0.03,
            },
            page: 1,
        };
        let lines = [
            at("등록번호 : 000-00-00000", 99.5, 0.1),
            at("상 호 : 예시 금속", 71.0, 0.2),
            at("대 표 자 : 김예시", 99.0, 0.3),
            at("개 업 연 월 일 : 2015 년 03 월 02 일", 98.0, 0.4),
            at("생 년 월 일 : 1980 년 01 월 01 일", 98.0, 0.5),
            at("업태 제조업 종목 금속가공", 88.0, 0.6),
            at("업태 도매업", 99.0, 0.7),
        ];
        let reading = read(&lines);
        let kept = evidence(&lines, &reading);
        assert_eq!(
            kept[1],
            serde_json::json!({
                "field": "trade_name", "text": "예시 금속", "confidence": 71.0,
                "left": 0.1_f32, "top": 0.2_f32, "width": 0.5_f32, "height": 0.03_f32,
            })
        );
        // Neither the 대표 nor the birth date is kept, nor any line's text.
        let written = kept.to_string();
        assert!(
            !written.contains("김예시") && !written.contains("1980") && !written.contains("대 표")
        );
        // The first 업태 is the claim's: the second, surer one does not clear it.
        assert_eq!(
            unsure(&lines, &reading, 90.0),
            ["trade_name", "sectors", "items"]
        );
    }

    #[test]
    fn a_corporations_certificate_reads_its_name_and_split_kinds() {
        let text = lines(
            "사업자등록증\n(법인사업자)\n등록번호: 000 - 00 - 00001\n법인명(단체명) :\n주식회사 예시\n\
             법인등록번호 : 000000-0000000\n개업연월일: 2020년 1월 9일\n사업장소재지: 예시시 예시구 예시길 2\n\
             업태 도매 및 소매업\n종목 기계부품",
        );
        let reading = read(&text);
        assert_eq!(reading.business_no.as_deref(), Some("0000000001"));
        assert_eq!(reading.trade_name.as_deref(), Some("주식회사 예시"));
        assert_eq!(reading.start_date, NaiveDate::from_ymd_opt(2020, 1, 9));
        assert_eq!(reading.sectors, ["도매 및 소매업"]);
        assert_eq!(reading.items, ["기계부품"]);
    }

    #[test]
    fn a_photo_without_a_number_says_why() {
        let none: Vec<Line> = Vec::new();
        assert_eq!(unread_reason(&none, &read(&none)), Some("no_text"));
        let menu = lines("오늘의 메뉴\n김치찌개 8,000원");
        assert_eq!(unread_reason(&menu, &read(&menu)), Some("no_number"));
    }
}
