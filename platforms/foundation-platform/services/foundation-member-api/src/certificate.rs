//! A member's photo of their business registration certificate (사업자등록증), read once by Amazon Textract.
//!
//! It is read as it is uploaded: the business claim's fields come filled as the certificate writes them, and its
//! 업태·종목 are kept, which the tax office's API never returns.
//!
//! The photo is kept beside its member's data key ([`crate::vault::MemberKeys::keep`]), outside every database backup, and goes with
//! them when they are erased. What the certificate says is ruled here ([`read`]) from Textract's lines; the 대표's
//! birth date or resident number is never taken, and the text is not kept.

use std::fmt::Write as _;

use anyhow::Context as _;
use async_trait::async_trait;
use aws_lc_rs::digest::{digest, SHA256};
use aws_sdk_textract::{
    primitives::Blob,
    types::{BlockType, Document},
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

use crate::inbox::{list, no_member, unsigned};
use crate::staff::{failed, is_member, staff_subject};
use crate::vault::MemberKeys;
use crate::{answer, audit, subject, uuid_parameter, AppState, Queries};

/// The most a photo may be: Textract's limit for one synchronous call.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
/// How long a staff member's link to a certificate's photo opens it.
const VIEW_SECONDS: u64 = 300;
/// What Textract reads in one call (a PDF of one page).
pub const MEDIA_TYPES: [&str; 3] = ["image/jpeg", "image/png", "application/pdf"];

/// Reads the lines of text in a document.
#[async_trait]
pub trait TextReader: Send + Sync {
    /// The lines of `document`, top to bottom; `None` when the reader refuses it (not a document it can read).
    async fn lines(&self, document: &[u8]) -> anyhow::Result<Option<Vec<String>>>;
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
    async fn lines(&self, document: &[u8]) -> anyhow::Result<Option<Vec<String>>> {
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
        Ok(Some(
            read.blocks()
                .iter()
                .filter(|block| block.block_type() == Some(&BlockType::Line))
                .filter_map(|block| block.text().map(str::to_owned))
                .collect(),
        ))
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

/// The value of the first line led by one of `labels`, or of the line after it when it holds none; `None` past
/// `longest` characters (no certificate's value is that long: a misread).
fn field(lines: &[String], labels: &[&str], longest: usize) -> Option<String> {
    let value = lines.iter().enumerate().find_map(|(at, line)| {
        let value = labels.iter().find_map(|label| labelled(line, label))?;
        Some(if value.is_empty() {
            lines.get(at + 1)?.trim().to_owned()
        } else {
            value
        })
    })?;
    (!value.is_empty() && value.chars().count() <= longest).then_some(value)
}

/// What `lines`, a certificate's text top to bottom, say.
// shortcut: an 업태·종목 or an address that wraps onto an unlabelled line keeps its first line only, until a photo
// shows one that matters (staff see the photo).
#[must_use]
pub fn read(lines: &[String]) -> Reading {
    // Literal patterns, which the tests below compile.
    let (Ok(number), Ok(date), Ok(sector), Ok(item)) = (
        Regex::new(r"(\d{3})\s*-\s*(\d{2})\s*-\s*(\d{5})"),
        Regex::new(r"(\d{4})\s*년\s*(\d{1,2})\s*월\s*(\d{1,2})\s*일"),
        Regex::new(r"업\s*태\s*:?\s*(.*?)\s*(?:종\s*목\s*:?\s*(.*))?$"),
        Regex::new(r"^\s*종\s*목\s*:?\s*(.+)$"),
    ) else {
        return Reading::default();
    };
    let business_no = lines.iter().find_map(|line| {
        number
            .captures(line)
            .map(|found| format!("{}{}{}", &found[1], &found[2], &found[3]))
    });
    let start_date = field(lines, &["개업연월일"], 40).and_then(|value| {
        let date = date.captures(&value)?;
        NaiveDate::from_ymd_opt(
            date[1].parse().ok()?,
            date[2].parse().ok()?,
            date[3].parse().ok()?,
        )
    });
    let (mut sectors, mut items) = (Vec::new(), Vec::new());
    for line in lines {
        if let Some(kinds) = sector.captures(line) {
            sectors.extend(kinds.get(1).map(|sector| sector.as_str().to_owned()));
            items.extend(kinds.get(2).map(|item| item.as_str().trim().to_owned()));
        } else if let Some(found) = item.captures(line) {
            items.push(found[1].trim().to_owned());
        }
    }
    sectors.retain(|sector| !sector.is_empty());
    items.retain(|item| !item.is_empty());
    Reading {
        business_no,
        trade_name: field(lines, &["상호", "법인명(단체명)", "법인명"], 200),
        start_date,
        address: field(lines, &["사업장소재지"], 300),
        sectors,
        items,
    }
}

/// Why a certificate read no number: Textract found no text, or no 등록번호 in it.
const fn unread_reason(lines: &[String], reading: &Reading) -> Option<&'static str> {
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
    drop(lines);
    match keep(&state, member_id, media_type, photo, &reading, reason).await {
        Ok(certificate) => (StatusCode::CREATED, Json(certificate)).into_response(),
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
         business_no, unread_reason, trade_name, start_date, address, sectors, items) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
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
             'items', to_jsonb(items), 'media_type', media_type, 'recorded_at', recorded_at) \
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

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{labelled, read, unread_reason, Reading};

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
            }
        );
        assert_eq!(unread_reason(&text, &reading), None);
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
        let none: Vec<String> = Vec::new();
        assert_eq!(unread_reason(&none, &read(&none)), Some("no_text"));
        let menu = lines("오늘의 메뉴\n김치찌개 8,000원");
        assert_eq!(unread_reason(&menu, &read(&menu)), Some("no_number"));
    }
}
