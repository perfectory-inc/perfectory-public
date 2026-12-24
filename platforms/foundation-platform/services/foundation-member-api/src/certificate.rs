//! A member's photo of their business registration certificate (사업자등록증), read once by Amazon Textract.
//!
//! It is read as it is uploaded: the business claim's fields come filled as the certificate writes them, and its
//! 업태·종목 are kept, which the tax office's API never returns.
//!
//! It is kept as pictures whose resident registration numbers are painted over ([`crate::papers`]), and goes with its
//! member when they are erased. What the certificate says is ruled here ([`read`]) from Textract's lines; the 대표's
//! birth date or resident number is never taken, and the text is not kept: only, for each field read, the box of the
//! line it was read from and that line's confidence ([`evidence`]), so staff see where on the photo it came from.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use anyhow::Context as _;
use async_trait::async_trait;
use aws_lc_rs::digest::{digest, SHA256};
use aws_sdk_textract::{
    primitives::Blob,
    types::{Block, BlockType, Document, Geometry},
};
use axum::{
    extract::State,
    http::{header::CONTENT_TYPE, HeaderMap, StatusCode},
};
use chrono::NaiveDate;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use service_shell::{Bytes, Caller, Json, Member, Path, Problem, Staff};
use sqlx::PgPool;
use uuid::Uuid;

use crate::business::{Asked, BusinessRegistry, Registered};
use crate::papers::{self, Masked, PaperId, Papers};
use crate::staff::is_member;
use crate::title_deed::starts_as_corporations;
use crate::vault::Vault;
use crate::{audit, contract, refusal::Reason, Answer, AppState, Queries};

/// The most a photo may be: Textract's limit for one synchronous call.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
/// How long an uploaded certificate may take to open, inside its request.
const OPENS_WITHIN: std::time::Duration = std::time::Duration::from_secs(60);
/// What we open.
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
    /// Its words, in order; none where the reader tells none apart.
    pub words: Vec<Word>,
}

/// A word of a line and where its corners are: its own top left, top right, bottom right and bottom left, as ratios of
/// the page's width and height.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Word {
    /// What it reads.
    pub text: String,
    /// Its corners, as its letters stand (a page may be held sideways).
    pub corners: [(f32, f32); 4],
}

impl AsRef<str> for Line {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

/// Reads the lines of text in a document.
#[async_trait]
pub trait TextReader: Send + Sync {
    /// The lines of `document`, a picture of one page, top to bottom; `None` when the reader refuses it.
    async fn lines(&self, document: &[u8]) -> anyhow::Result<Option<Vec<Line>>>;
}

/// Where `block`'s own corners are, its top left first.
fn corners_of(block: &Block) -> Option<[(f32, f32); 4]> {
    let polygon = block.geometry()?.polygon();
    let corners: Vec<(f32, f32)> = polygon.iter().map(|point| (point.x(), point.y())).collect();
    corners.try_into().ok()
}

/// The lines among Textract's blocks, each with its words.
fn lines_of(blocks: &[Block]) -> Vec<Line> {
    let words: BTreeMap<&str, &Block> = blocks
        .iter()
        .filter(|block| block.block_type() == Some(&BlockType::Word))
        .filter_map(|block| Some((block.id()?, block)))
        .collect();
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
                page: 1,
                words: block
                    .relationships()
                    .iter()
                    .flat_map(aws_sdk_textract::types::Relationship::ids)
                    .filter_map(|id| {
                        let word = words.get(id.as_str())?;
                        Some(Word {
                            text: word.text()?.to_owned(),
                            corners: corners_of(word)?,
                        })
                    })
                    .collect(),
            })
        })
        .collect()
}

/// Amazon Textract's `DetectDocumentText`, with the task's credentials.
pub struct Textract(aws_sdk_textract::Client);

impl Textract {
    /// Textract in the task's region.
    pub async fn new() -> Self {
        // Textract takes about a page a second of an account: a page refused for that is sent again, a little later.
        let config = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .retry_config(aws_config::retry::RetryConfig::standard().with_max_attempts(6))
            .load()
            .await;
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
                return Err(anyhow::Error::new(error).context("Textract did not read a page"))
            }
        };
        Ok(Some(lines_of(read.blocks())))
    }
}

/// What a certificate says, as far as the rules read it.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Reading {
    /// 등록번호, ten digits.
    pub business_no: Option<String>,
    /// 상호 or 법인명(단체명).
    pub trade_name: Option<String>,
    /// 법인등록번호, thirteen digits; none on a sole proprietor's.
    pub corp_no: Option<String>,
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
    /// Its field: `business_no`, `trade_name`, `corp_no`, `start_date`, `address`, `sectors` or `items`.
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
fn field(lines: &[impl AsRef<str>], labels: &[&str], longest: usize) -> Option<(String, usize)> {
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

/// What `lines`, a certificate's text top to bottom, say.
// shortcut: an 업태·종목 or an address that wraps onto an unlabelled line keeps its first line only, until a photo
// shows one that matters (staff see the photo).
#[must_use]
pub fn read(lines: &[impl AsRef<str>]) -> Reading {
    // Literal patterns, which the tests below compile.
    let (Ok(number), Ok(corporate), Ok(date), Ok(sector), Ok(item)) = (
        Regex::new(r"(\d{3})\s*-\s*(\d{2})\s*-\s*(\d{5})"),
        Regex::new(r"^(\d{6})\s*-\s*(\d{7})$"),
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
    // A person's number never passes: `papers` has masked one, and it does not start as a corporation's.
    let corp_no = field(lines, &["법인등록번호"], 40).and_then(|(value, at)| {
        let found = corporate.captures(&value)?;
        let number = format!("{}{}", &found[1], &found[2]);
        starts_as_corporations(&number).then_some((number, at))
    });
    let start_date = field(lines, &["개업연월일"], 40).and_then(|(value, at)| {
        let date = date.captures(&value)?;
        let date = NaiveDate::from_ymd_opt(
            date[1].parse().ok()?,
            date[2].parse().ok()?,
            date[3].parse().ok()?,
        )?;
        Some((date, at))
    });
    let address = field(lines, &["사업장소재지"], 300);
    for (name, value) in [
        ("business_no", &business_no),
        ("trade_name", &trade_name),
        ("corp_no", &corp_no),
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
        let mut kind = |field, kinds: &mut Vec<String>, value: &str| {
            let value = value.trim();
            if !value.is_empty() {
                trace(field, at, value);
                kinds.push(value.to_owned());
            }
        };
        if let Some(found) = sector.captures(line.as_ref()) {
            if let Some(value) = found.get(1) {
                kind("sectors", &mut sectors, value.as_str());
            }
            if let Some(value) = found.get(2) {
                kind("items", &mut items, value.as_str());
            }
        } else if let Some(found) = item.captures(line.as_ref()) {
            kind("items", &mut items, &found[1]);
        }
    }
    Reading {
        business_no: business_no.map(|(value, _)| value),
        trade_name: trade_name.map(|(value, _)| value),
        corp_no: corp_no.map(|(value, _)| value),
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
                "page": line.page,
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
fn representatives(lines: &[impl AsRef<str>]) -> Vec<String> {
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

/// The type of the photo in a request's body, one of [`MEDIA_TYPES`].
///
/// # Errors
/// It is of another type, or says none.
pub(crate) fn photo_type(headers: &HeaderMap) -> Result<&'static str, Reason> {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        .and_then(|value| {
            MEDIA_TYPES
                .into_iter()
                .find(|known| known.eq_ignore_ascii_case(value))
        })
        .ok_or(Reason::PhotoType)
}

/// 사업자등록증 사진(JPEG·PNG·PDF, 10MB 까지)을 올리면 한 번 읽어 등록번호·상호·개업일·사업장 주소·업태·종목을 답한다. 사업자 인증 신청 칸을 채우는 데 쓴다(신청은 POST /v1/members/me/businesses). 올린 그대로는 남기지 않는다: 쪽마다 그림으로 바꿔 주민등록번호의 뒤 6자리를 칠한 것만 남기고, 회원과 함께 지워진다.
#[utoipa::path(
    post,
    path = "/v1/members/me/business-certificates",
    operation_id = "uploadBusinessCertificate",
    request_body(content((inline(contract::Photo) = "image/jpeg"), (inline(contract::Photo) = "image/png"), (inline(contract::Photo) = "application/pdf"))),
    responses(
        (status = 201, description = "올린 등록증과 읽은 것(못 읽었으면 unread_reason).", body = contract::BusinessCertificate),
        (status = 413, description = "10MB 를 넘는다."),
        (status = 415, description = "JPEG·PNG·PDF 가 아니다."),
        (status = 422, description = "code empty 빈 본문, unreadable 열 수 없는 파일(깨졌거나 암호가 걸림), too_many_pages 쪽이 x-member.certificates.pages 보다 많음. 아무것도 남기지 않는다."),
        (status = 429, description = "지난 하루 읽기가 x-member.certificates.per_day 에 닿았다(못 읽은 것도 센다, 한 장마다 유료 읽기)."),
    )
)]
pub(crate) async fn upload(
    State(state): State<AppState>,
    caller: Caller<Member>,
    headers: HeaderMap,
    Bytes(photo): Bytes,
) -> Answer<(StatusCode, Json<Value>)> {
    let media_type = photo_type(&headers)?;
    if photo.is_empty() {
        return Err(Reason::PhotoEmpty.into());
    }
    let member_id = caller.member_id;
    // Each read is paid, so it is counted before it, whatever it says; one Textract did not answer is given back.
    let mut tx = state.pool.begin().await?;
    let per_day = state.queries.certificates_per_day;
    if !take_an_upload(&mut tx, member_id, None, per_day).await? {
        return Err(Reason::TooManyUploads.into());
    }
    tx.commit().await?;
    let most = state.queries.certificate_pages;
    let read_pages = async {
        let Some(opened) = state.papers.opener.open(&photo, most, OPENS_WITHIN).await? else {
            return Ok(Err(Reason::PhotoUnreadable));
        };
        if opened.count > most {
            return Ok(Err(Reason::TooManyPages));
        }
        state.papers.mask(opened.pages, false).await.map(Ok)
    };
    let paper = match read_pages.await {
        Ok(paper) => paper?,
        Err(error) => {
            give_an_upload_back(&state.pool, member_id, "certificate").await;
            return Err(Problem::unavailable(error));
        }
    };
    let reading = read(&paper.lines);
    let floor = state.queries.certificate_confidence_floor;
    let unsure = unsure(&paper.lines, &reading, floor);
    let mut certificate = keep(&state, member_id, media_type, &photo, &paper, &reading).await?;
    certificate["unsure"] = json!(unsure);
    Ok((StatusCode::CREATED, Json(certificate)))
}

/// Counts one more upload by `member_id` in `tx`, a certificate's or the document's whose photo will be `document`, or
/// `false` when the last day holds `per_day` of its kind: one of a member's at a time, so uploads sent together are
/// counted too. The caller commits before it waits for anyone else. A document's photo named here whose document is
/// then not written is deleted by the erasure run ([`crate::erasure`]).
pub(crate) async fn take_an_upload(
    tx: &mut sqlx::PgConnection,
    member_id: Uuid,
    document: Option<&str>,
    per_day: i64,
) -> sqlx::Result<bool> {
    let kind = document.map_or("certificate", |_| "document");
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1 || ':' || $2::text, 0))")
        .bind(kind)
        .bind(member_id)
        .execute(&mut *tx)
        .await?;
    let today: i64 = sqlx::query_scalar(
        "SELECT count(*) FILTER (WHERE kind = $2) - count(*) FILTER (WHERE kind = $2 || '_returned') \
         FROM member.business_certificate_attempt \
         WHERE member_id = $1 AND attempted_at > now() - interval '1 day'",
    )
    .bind(member_id)
    .bind(kind)
    .fetch_one(&mut *tx)
    .await?;
    if today >= per_day {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO member.business_certificate_attempt (member_id, kind, object_key) VALUES ($1, $2, $3)",
    )
    .bind(member_id)
    .bind(kind)
    .bind(document)
    .execute(&mut *tx)
    .await?;
    Ok(true)
}

/// Gives `member_id` back the upload of `kind` they just took: the photo's store or its reader failed, not they. The
/// failure is what the caller answers, so one here is only logged.
pub(crate) async fn give_an_upload_back(pool: &PgPool, member_id: Uuid, kind: &str) {
    let given = sqlx::query(
        "INSERT INTO member.business_certificate_attempt (member_id, kind) VALUES ($1, $2 || '_returned')",
    )
    .bind(member_id)
    .bind(kind)
    .execute(pool)
    .await;
    if let Err(error) = given {
        tracing::error!(%member_id, kind, %error, "an upload was not given back");
    }
}

/// What a certificate's row says of its file.
pub(crate) struct File<'a> {
    /// What it was uploaded as.
    pub media_type: &'a str,
    /// Its bytes' SHA-256 in hexadecimal digits.
    pub sha256: &'a str,
    /// How many they were.
    pub bytes: i32,
    /// `upload`, or the import's `gongzzang-import`.
    pub source: &'a str,
}

/// Writes `member_id`'s certificate `certificate_id`, whose pages are kept as `object`: what `paper` says and how it was
/// painted (`sealed`: its numbers' first digits). Why its number was not read, if it was not.
pub(crate) async fn record(
    tx: &mut sqlx::PgConnection,
    (member_id, certificate_id, object): (Uuid, Uuid, &str),
    file: &File<'_>,
    (paper, sealed): (&Masked, Option<Vec<u8>>),
    reading: &Reading,
) -> anyhow::Result<Option<&'static str>> {
    let reason = unread_reason(&paper.lines, reading);
    sqlx::query(
        "INSERT INTO member.business_certificate (certificate_id, member_id, object_key, sha256, media_type, bytes, \
         business_no, unread_reason, trade_name, start_date, address, sectors, items, evidence, source) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(certificate_id)
    .bind(member_id)
    .bind(object)
    .bind(file.sha256)
    .bind(file.media_type)
    .bind(file.bytes)
    .bind(&reading.business_no)
    .bind(reason)
    .bind(&reading.trade_name)
    .bind(reading.start_date)
    .bind(&reading.address)
    .bind(&reading.sectors)
    .bind(&reading.items)
    .bind(evidence(&paper.lines, reading))
    .bind(file.source)
    .execute(&mut *tx)
    .await?;
    papers::record(tx, PaperId::Certificate(certificate_id), paper, sealed).await?;
    Ok(reason)
}

/// `body`'s SHA-256 in hexadecimal digits.
pub(crate) fn sha256(body: &[u8]) -> String {
    digest(&SHA256, body)
        .as_ref()
        .iter()
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// Keeps `paper`, painted from the uploaded `photo`, as `member_id`'s certificate: the certificate as
/// `BusinessCertificate`.
async fn keep(
    state: &AppState,
    member_id: Uuid,
    media_type: &str,
    photo: &[u8],
    paper: &Masked,
    reading: &Reading,
) -> anyhow::Result<Value> {
    let certificate_id = Uuid::now_v7();
    let object = format!("certificates/{certificate_id}");
    let file = File {
        media_type,
        sha256: &sha256(photo),
        bytes: i32::try_from(photo.len()).context("a photo past i32")?,
        source: "upload",
    };
    // The pages first, no transaction waiting for them: pages not kept leave no row. Pages whose row then fails stay
    // until their member is erased, which deletes every paper under them.
    state.papers.keep(member_id, &object, paper).await?;
    let sealed = papers::seal(&*state.vault, member_id, certificate_id, paper).await?;
    let mut tx = state.pool.begin().await?;
    let of = (member_id, certificate_id, object.as_str());
    let reason = record(&mut tx, of, &file, (paper, sealed), reading).await?;
    audit(
        &mut tx,
        "business.certificate",
        &format!("member:{member_id}"),
        &member_id.to_string(),
        &json!({ "certificate_id": certificate_id }),
    )
    .await?;
    tx.commit().await?;
    let mut certificate = serde_json::to_value(reading)?;
    certificate["certificate_id"] = json!(certificate_id);
    certificate["unread_reason"] = json!(reason);
    Ok(certificate)
}

/// 직원이 회원이 올린 사업자등록증을 본다: 최신 20장, 각 쪽을 5분 동안 여는 서명 링크(주민등록번호 뒤 6자리는 칠해져 있다)와 읽은 것. 볼 때마다 감사한다.
#[utoipa::path(
    get,
    path = "/v1/staff/members/{member_id}/business-certificates",
    operation_id = "staffMemberBusinessCertificates",
    responses(
        (status = 200, description = "그 회원의 등록증들, 최신 것 먼저.", body = [contract::StaffBusinessCertificate]),
        (status = 404, description = "그런 회원이 없거나 탈퇴했다."),
    )
)]
pub(crate) async fn staff_list(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(member_id): Path<Uuid>,
) -> Answer<Json<Vec<Value>>> {
    let certificates = state
        .queries
        .staff_certificates(&state.pool, &state.papers, &caller.staff_id, member_id)
        .await?;
    Ok(Json(certificates.ok_or(Reason::NoSuchMember)?))
}

impl Queries {
    /// `member_id`'s certificates as `staff` see them, the newest first, each with links to its pages; `None` when they
    /// are no member now. The look is audited, with the certificates it showed.
    ///
    /// # Errors
    /// The store cannot be read or written, or a link cannot be signed.
    pub async fn staff_certificates(
        &self,
        pool: &PgPool,
        papers: &Papers,
        staff: &str,
        member_id: Uuid,
    ) -> anyhow::Result<Option<Vec<Value>>> {
        let mut reads = pool.acquire().await?;
        if !is_member(&mut reads, member_id).await? {
            return Ok(None);
        }
        let rows: Vec<(String, Option<i16>, Option<bool>, Value)> = sqlx::query_as(&format!(
            "SELECT c.object_key, k.pages, k.waits_for IS NOT NULL, \
             jsonb_build_object('certificate_id', c.certificate_id, \
             'business_no', c.business_no, 'unread_reason', c.unread_reason, 'trade_name', c.trade_name, \
             'start_date', c.start_date, 'address', c.address, 'sectors', to_jsonb(c.sectors), \
             'items', to_jsonb(c.items), 'evidence', c.evidence, 'recorded_at', c.recorded_at) \
             FROM member.business_certificate c {} WHERE c.member_id = $1 \
             ORDER BY c.recorded_at DESC, c.certificate_id DESC LIMIT 20",
            papers::newest("certificate_id", "c.certificate_id")
        ))
        .bind(member_id)
        .fetch_all(&mut *reads)
        .await?;
        // Signing a link may wait for our credentials: no connection waits with it.
        drop(reads);
        let mut certificates = Vec::with_capacity(rows.len());
        for (object, pages, waiting, mut certificate) in rows {
            papers
                .shown(member_id, &object, pages.zip(waiting), &mut certificate)
                .await?;
            certificates.push(certificate);
        }
        let shown: Vec<&Value> = certificates.iter().map(|c| &c["certificate_id"]).collect();
        let mut tx = pool.begin().await?;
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
    /// Certificates read.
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

/// Counts what the imported certificate `lines` say and raises the membership it bears out, or counts why not (owner
/// 2026-12-21).
///
/// When the tax office finds its number, opening date and 대표 (01) for a business the member holds by the import, the
/// membership is raised to the tax office's, asked with the member's own verified name, which the certificate must name as
/// its 대표; otherwise it stays as it is, and nobody is asked to verify again.
///
/// # Errors
/// The store cannot be read or written.
pub(crate) async fn bear_out(
    pool: &PgPool,
    vault: &dyn Vault,
    registry: &dyn BusinessRegistry,
    member_id: Uuid,
    (lines, reading): (&[Line], &Reading),
    report: &mut ImportedReading,
) -> anyhow::Result<()> {
    let names = representatives(lines);
    report.read += 1;
    report.business_no += u64::from(reading.business_no.is_some());
    report.start_date += u64::from(reading.start_date.is_some());
    report.name += u64::from(!names.is_empty());
    if let Err(why) = raise(pool, vault, registry, member_id, reading, &names, report).await? {
        *report.not_verified.entry(why.to_owned()).or_default() += 1;
    }
    Ok(())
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
    let name = vault.open(member_id, "name", contact_id, &sealed).await?;
    Ok(Some(name.trim().to_owned()))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{
        evidence, labelled, read, representatives, unread_reason, unsure, Frame, Line, Reading,
        Traced,
    };

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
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
                corp_no: None,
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
            words: Vec::new(),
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
                "field": "trade_name", "text": "예시 금속", "confidence": 71.0, "page": 1,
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
             법인등록번호 : 110111 - 0123456\n개업연월일: 2020년 1월 9일\n사업장소재지: 예시시 예시구 예시길 2\n\
             업태 도매 및 소매업\n종목 기계부품",
        );
        let reading = read(&text);
        assert_eq!(reading.business_no.as_deref(), Some("0000000001"));
        assert_eq!(reading.trade_name.as_deref(), Some("주식회사 예시"));
        assert_eq!(reading.corp_no.as_deref(), Some("1101110123456"));
        assert_eq!(reading.start_date, NaiveDate::from_ymd_opt(2020, 1, 9));
        assert_eq!(reading.sectors, ["도매 및 소매업"]);
        assert_eq!(reading.items, ["기계부품"]);
    }

    #[test]
    fn a_corporations_number_is_read_on_its_own_label_and_a_persons_never() {
        for (text, read_as) in [
            ("법 인 등 록 번 호 :\n110111-0123456", Some("1101110123456")),
            // A person's, masked or whole; a sole proprietor's empty field; a number with no label of its own.
            ("법인등록번호 : 990101-1******", None),
            ("법인등록번호 : 990101-1234567", None),
            ("법인등록번호 :\n개업연월일 : 2020년 1월 9일", None),
            ("110111-0123456", None),
        ] {
            assert_eq!(read(&lines(text)).corp_no.as_deref(), read_as, "{text}");
        }
    }

    #[test]
    fn a_photo_without_a_number_says_why() {
        let none: Vec<String> = Vec::new();
        assert_eq!(unread_reason(&none, &read(&none)), Some("no_text"));
        let menu = lines("오늘의 메뉴\n김치찌개 8,000원");
        assert_eq!(unread_reason(&menu, &read(&menu)), Some("no_number"));
    }
}
