//! A company agent's documents (회사 담당자, not its 대표): the power of attorney (위임장) and the 대표's seal
//! certificate (인감증명서), and a direct listing's title deed (등기사항증명서).
//!
//! A business claim by an agent brings them, and staff check them (verification brief 12.0z, owner 2026-12-02). A
//! direct listing's lister uploads its deed, and an agent's two documents, for the listing: staff compare the deed
//! with the listing before publishing it (owner 2026-12-21, [`crate::title_deed`]); nothing else of a document is
//! read.
//!
//! Each photo is a member document (`member.broker_document`, beside the old Gongzzang's documents the import copied),
//! kept beside its member's data key ([`crate::vault::MemberKeys::keep`]), outside every database backup, and goes with
//! them when they are erased. Staff open a member's documents by links that last minutes, each
//! look audited.

use std::fmt::Write as _;

use anyhow::Context as _;
use aws_lc_rs::digest::{digest, SHA256};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header::CONTENT_TYPE, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::certificate::MEDIA_TYPES;
use crate::inbox::{list, no_member, unsigned};
use crate::staff::{failed, is_member, staff_subject};
use crate::{answer, audit, subject, uuid_parameter, AppState};

/// What an agent brings, a power of attorney and the 대표's seal certificate, and a direct listing's title deed.
pub const KINDS: [&str; 3] = [
    "power_of_attorney",
    "seal_certificate",
    crate::title_deed::KIND,
];
/// How long a staff member's link to a document opens it.
const VIEW_SECONDS: u64 = 300;

/// `?kind=&listing_id=` of an upload.
#[derive(Deserialize)]
pub struct KindQuery {
    /// One of [`KINDS`].
    kind: String,
    /// The caller's listing the document is for: a title deed's always.
    listing_id: Option<Uuid>,
}

/// `POST /v1/members/me/business-documents?kind=`: the caller's photo of a power of attorney or a seal certificate
/// (the body, as its `Content-Type`), kept unread; `201` with its id (`BusinessDocument`).
pub async fn upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<KindQuery>,
    photo: Bytes,
) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    let Some(kind) = KINDS.iter().find(|known| **known == query.kind) else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "result": "kind" })),
        )
            .into_response();
    };
    if *kind == crate::title_deed::KIND && query.listing_id.is_none() {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "result": "listing" })),
        )
            .into_response();
    }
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
    if let Some(listing_id) = query.listing_id {
        // The listing service's newest event of the listing names its owner.
        let theirs: sqlx::Result<bool> = sqlx::query_scalar(
            "SELECT coalesce((SELECT owner_member_id = $2 FROM member.listing_event WHERE listing_id = $1::text \
             ORDER BY version DESC LIMIT 1), false)",
        )
        .bind(listing_id)
        .bind(member_id)
        .fetch_one(&state.pool)
        .await;
        match theirs {
            Ok(true) => {}
            Ok(false) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({ "result": "listing" })),
                )
                    .into_response()
            }
            Err(error) => return failed("a listing's owner read", &error.into()),
        }
    }
    match keep(&state, member_id, kind, media_type, photo, query.listing_id).await {
        Ok(Some((document_id, kind, job))) => {
            if let Some(job) = job {
                crate::title_deed::follow(state.clone(), document_id, job);
            }
            (
                StatusCode::CREATED,
                Json(json!({ "document_id": document_id, "kind": kind })),
            )
                .into_response()
        }
        Ok(None) => StatusCode::TOO_MANY_REQUESTS.into_response(),
        Err(error) => failed("a business document's keeping", &error),
    }
}

/// Keeps `photo` as `member_id`'s document of `kind`, for `listing` if one: its id and kind, those of the same file kept
/// before, or `None` past `x-member.business_documents.per_day` uploads in the last day (one member's uploads at a
/// time). A new title deed's reading starts: its Textract job comes back, to be followed.
async fn keep(
    state: &AppState,
    member_id: Uuid,
    kind: &str,
    media_type: &str,
    photo: Bytes,
    listing: Option<Uuid>,
) -> anyhow::Result<Option<(Uuid, String, Option<String>)>> {
    let mut tx = state.pool.begin().await?;
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('business_document:' || $1::text, 0))",
    )
    .bind(member_id)
    .execute(&mut *tx)
    .await?;
    let today: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM member.broker_document \
         WHERE member_id = $1 AND document_type = ANY ($2) AND recorded_at > now() - interval '1 day'",
    )
    .bind(member_id)
    .bind(KINDS)
    .fetch_one(&mut *tx)
    .await?;
    if today >= state.queries.business_documents_per_day {
        return Ok(None);
    }
    let document_id = Uuid::now_v7();
    let sha256 = digest(&SHA256, &photo)
        .as_ref()
        .iter()
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        });
    // A file kept before is that document: one row a file (UNIQUE member_id, sha256).
    let before: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT document_id, document_type FROM member.broker_document WHERE member_id = $1 AND sha256 = $2",
    )
    .bind(member_id)
    .bind(&sha256)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((document_id, kind)) = before {
        if let Some(listing_id) = listing {
            // The same file for another listing is that document there too, read once.
            sqlx::query(
                "INSERT INTO member.listing_document (document_id, listing_id, textract_job) \
                 SELECT $1, $2, (SELECT textract_job FROM member.listing_document WHERE document_id = $1 \
                                 AND textract_job IS NOT NULL LIMIT 1) \
                 ON CONFLICT DO NOTHING",
            )
            .bind(document_id)
            .bind(listing_id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }
        return Ok(Some((document_id, kind, None)));
    }
    let object = format!("business-documents/{document_id}");
    sqlx::query(
        "INSERT INTO member.broker_document \
         (document_id, member_id, document_type, object_key, sha256, media_type, bytes) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(document_id)
    .bind(member_id)
    .bind(kind)
    .bind(&object)
    .bind(&sha256)
    .bind(media_type)
    .bind(i32::try_from(photo.len()).context("a photo past i32")?)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        "business.document",
        &format!("member:{member_id}"),
        &member_id.to_string(),
        &json!({ "document_id": document_id, "kind": kind }),
    )
    .await?;
    // The row waits for the photo: a photo not kept leaves no row.
    state
        .files
        .keep(member_id, &object, photo.into(), media_type)
        .await?;
    let job = match listing {
        Some(listing_id) => {
            attach(
                state,
                &mut tx,
                (member_id, document_id),
                kind,
                &object,
                listing_id,
            )
            .await?
        }
        None => None,
    };
    tx.commit().await?;
    Ok(Some((document_id, kind.to_owned(), job)))
}

/// Puts the new document `document_id` of `member_id` on their listing `listing_id`; a title deed's reading starts
/// (its Textract job, or none when Textract refused it: an unread reading).
async fn attach(
    state: &AppState,
    tx: &mut sqlx::PgConnection,
    (member_id, document_id): (Uuid, Uuid),
    kind: &str,
    object: &str,
    listing_id: Uuid,
) -> anyhow::Result<Option<String>> {
    let job = if kind == crate::title_deed::KIND {
        let (bucket, key) = state.files.location(member_id, object)?;
        state.reader.start(&bucket, &key).await?
    } else {
        None
    };
    sqlx::query("INSERT INTO member.listing_document (document_id, listing_id, textract_job) VALUES ($1, $2, $3)")
        .bind(document_id)
        .bind(listing_id)
        .bind(&job)
        .execute(&mut *tx)
        .await?;
    if kind == crate::title_deed::KIND && job.is_none() {
        sqlx::query("INSERT INTO member.title_deed_reading (document_id, unread_reason) VALUES ($1, 'refused')")
            .bind(document_id)
            .execute(&mut *tx)
            .await?;
    }
    Ok(job)
}

/// `GET /v1/staff/members/{member_id}/business-documents`: the member's documents for staff.
///
/// An agent's, and those the import copied from the old Gongzzang, the newest first, each with a link that opens it
/// for [`VIEW_SECONDS`] (`StaffBusinessDocument`); each look is audited.
pub async fn staff_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<Uuid>,
) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    match staff_documents(&state, &staff, member_id).await {
        Ok(Some(documents)) => Json(documents).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed("a member's business documents", &error),
    }
}

/// `member_id`'s newest 20 documents as `staff` see them; `None` when they are no member now.
async fn staff_documents(
    state: &AppState,
    staff: &str,
    member_id: Uuid,
) -> anyhow::Result<Option<Vec<Value>>> {
    let mut tx = state.pool.begin().await?;
    if !is_member(&mut tx, member_id).await? {
        return Ok(None);
    }
    let rows: Vec<(String, Value)> = sqlx::query_as(
        "SELECT object_key, jsonb_build_object('document_id', document_id, 'document_type', document_type, \
         'media_type', media_type, 'recorded_at', recorded_at) FROM member.broker_document WHERE member_id = $1 \
         ORDER BY recorded_at DESC, document_id DESC LIMIT 20",
    )
    .bind(member_id)
    .fetch_all(&mut *tx)
    .await?;
    let lasts = std::time::Duration::from_secs(VIEW_SECONDS);
    let expires_at = chrono::Utc::now() + lasts;
    let mut documents = Vec::with_capacity(rows.len());
    for (object, mut document) in rows {
        document["url"] = json!(state.files.view_url(member_id, &object, lasts).await?);
        document["url_expires_at"] = json!(expires_at);
        documents.push(document);
    }
    let shown: Vec<&Value> = documents.iter().map(|d| &d["document_id"]).collect();
    audit(
        &mut tx,
        "staff.document_view",
        &format!("staff:{staff}"),
        &member_id.to_string(),
        &json!({ "document_ids": shown }),
    )
    .await?;
    tx.commit().await?;
    Ok(Some(documents))
}

/// The routes' `OpenAPI` paths.
#[must_use]
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let photo = json!({ "schema": { "type": "string", "format": "binary" } });
    let Value::Object(paths) = json!({
        "/v1/members/me/business-documents": {
            "post": {
                "operationId": "uploadBusinessDocument",
                "summary": "회사 담당자(대표가 아닌 사람)가 사업자 인증 신청에 낼 위임장(power_of_attorney) 또는 대표의 인감증명서(seal_certificate), 직거래 매물을 올린 사람이 그 매물의 등기부(title_deed, 등기사항증명서) 사진(JPEG·PNG·PDF, 10MB 까지)을 올린다. 신청(POST /v1/members/me/businesses 의 agent)에 그 id 를 넣거나 listing_id 로 자기 매물에 붙이면 직원이 본다. 등기부는 listing_id 가 꼭 있고, Textract 가 소재지·소유자를 읽어 직원 카드에 보인다(GET /v1/staff/listings/{listing_id}/ownership). 같은 파일을 다시 올리면 전에 남긴 것의 id 와 종류를 돌려준다. 사진은 회원과 함께 지워지고, 붙은 매물이 모두 닫히고 낸 사업자 신청이 모두 직원 결정된 지 30일 뒤에도 지워진다(신청과 결정 기록은 남는다). 위임장·인감증명서는 글자를 읽지 않는다.",
                "security": [{ "memberToken": [] }],
                "parameters": [
                    { "name": "kind", "in": "query", "required": true, "schema": { "enum": KINDS } },
                    { "name": "listing_id", "in": "query", "required": false, "schema": { "type": "string", "format": "uuid" },
                      "description": "이 서류를 붙일 자기 매물(직거래 소유 확인). 등기부는 꼭 있다." }
                ],
                "requestBody": {
                    "required": true,
                    "content": { "image/jpeg": photo, "image/png": photo, "application/pdf": photo }
                },
                "responses": {
                    "201": answer("남긴 서류의 id 와 종류.", "BusinessDocument"),
                    "401": unsigned(),
                    "404": no_member(),
                    "413": { "description": "10MB 를 넘는다." },
                    "415": { "description": "JPEG·PNG·PDF 가 아니다." },
                    "422": { "description": "result kind 종류가 셋 중 하나가 아님, listing 등기부에 listing_id 가 없거나 자기 매물이 아님, empty 빈 본문. 아무것도 남기지 않는다." },
                    "429": { "description": "지난 하루 올린 서류가 x-member.business_documents.per_day 에 닿았다." },
                    "503": { "description": "로그인 토큰의 서명 키를 읽지 못했다." }
                }
            }
        },
        "/v1/staff/members/{member_id}/business-documents": {
            "get": {
                "operationId": "staffMemberBusinessDocuments",
                "summary": "직원이 회원의 서류(올린 위임장·인감증명서, 옛 공짱에서 가져온 서류)를 본다: 최신 20장, 각 사진을 5분 동안 여는 서명 링크. 볼 때마다 감사한다.",
                "security": [{ "staffToken": [] }],
                "parameters": [uuid_parameter("member_id")],
                "responses": {
                    "200": list("그 회원의 서류들, 최신 것 먼저.", "StaffBusinessDocument"),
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
