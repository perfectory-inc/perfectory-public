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
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{Bytes, Caller, Json, Member, Path, Query, Staff};
use utoipa::IntoParams;
use uuid::Uuid;

use crate::certificate::{give_an_upload_back, photo_type, take_an_upload};
use crate::staff::is_member;
use crate::{audit, contract, refusal::Reason, Answer, AppState};

/// What an agent brings, a power of attorney and the 대표's seal certificate, and a direct listing's title deed.
pub const KINDS: [&str; 3] = [
    "power_of_attorney",
    "seal_certificate",
    crate::title_deed::KIND,
];
/// How long a staff member's link to a document opens it.
const VIEW_SECONDS: u64 = 300;

/// `?kind=&listing_id=` of an upload.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct KindQuery {
    /// 서류 종류: `power_of_attorney`, `seal_certificate` 또는 `title_deed`.
    // One of [`KINDS`].
    kind: String,
    /// 이 서류를 붙일 자기 매물. 등기부에는 꼭 있다.
    #[param(value_type = Uuid, required = false)]
    listing_id: Option<Uuid>,
}

/// 회사 담당자(대표가 아닌 사람)가 사업자 인증 신청에 낼 위임장(`power_of_attorney`) 또는 대표의 인감증명서(`seal_certificate`), 직거래 매물을 올린 사람이 그 매물의 등기부(`title_deed`, 등기사항증명서) 사진(JPEG·PNG·PDF, 10MB 까지)을 올린다. 신청(POST /v1/members/me/businesses 의 agent)에 그 id 를 넣거나 `listing_id` 로 자기 매물에 붙이면 직원이 본다. 등기부는 `listing_id` 가 꼭 있고, Textract 가 소재지·소유자를 읽어 직원 카드에 보인다(`GET /v1/staff/listings/{listing_id}/ownership`). 같은 파일을 다시 올리면 전에 남긴 것의 id 와 종류를 돌려준다. 사진은 회원과 함께 지워지고, 붙은 매물이 모두 닫히고 낸 사업자 신청이 모두 직원 결정된 지 30일 뒤에도 지워진다(신청과 결정 기록은 남는다). 위임장·인감증명서는 글자를 읽지 않는다.
#[utoipa::path(
    post,
    path = "/v1/members/me/business-documents",
    operation_id = "uploadBusinessDocument",
    params(KindQuery),
    request_body(content((inline(contract::Photo) = "image/jpeg"), (inline(contract::Photo) = "image/png"), (inline(contract::Photo) = "application/pdf"))),
    responses(
        (status = 201, description = "남긴 서류의 id 와 종류.", body = contract::BusinessDocument),
        (status = 413, description = "10MB 를 넘는다."),
        (status = 415, description = "JPEG·PNG·PDF 가 아니다."),
        (status = 422, description = "code kind 종류가 셋 중 하나가 아님, listing 등기부에 listing_id 가 없거나 자기 매물이 아님, empty 빈 본문. 아무것도 남기지 않는다."),
        (status = 429, description = "지난 하루 올린 서류가 x-member.business_documents.per_day 에 닿았다."),
    )
)]
pub(crate) async fn upload(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Query(KindQuery { kind, listing_id }): Query<KindQuery>,
    headers: HeaderMap,
    Bytes(photo): Bytes,
) -> Answer<(StatusCode, Json<Value>)> {
    let kind = *KINDS
        .iter()
        .find(|known| **known == kind)
        .ok_or(Reason::DocumentKind)?;
    if kind == crate::title_deed::KIND && listing_id.is_none() {
        return Err(Reason::DocumentListing.into());
    }
    let media_type = photo_type(&headers)?;
    if photo.is_empty() {
        return Err(Reason::PhotoEmpty.into());
    }
    let member_id = caller.member_id;
    if let Some(listing_id) = listing_id {
        // The listing service's newest event of the listing names its owner.
        let theirs: bool = sqlx::query_scalar(
            "SELECT coalesce((SELECT owner_member_id = $2 FROM member.listing_event WHERE listing_id = $1::text \
             ORDER BY version DESC LIMIT 1), false)",
        )
        .bind(listing_id)
        .bind(member_id)
        .fetch_one(&state.pool)
        .await?;
        if !theirs {
            return Err(Reason::DocumentListing.into());
        }
    }
    let (document_id, kind, job) = keep(&state, member_id, kind, media_type, photo, listing_id)
        .await?
        .ok_or(Reason::TooManyUploads)?;
    if let Some(job) = job {
        crate::title_deed::follow(state, document_id, job);
    }
    let answer = json!({ "document_id": document_id, "kind": kind });
    Ok((StatusCode::CREATED, Json(answer)))
}

/// Keeps `photo` as `member_id`'s document of `kind`, for `listing` if one: its id and kind, those of the same file kept
/// before, or `None` past `x-member.business_documents.per_day` uploads in the last day. A new title deed's reading
/// starts: its Textract job comes back, to be followed.
///
/// No transaction waits for the photo's keeping or for Textract: the upload is counted before them, its rows are
/// written after them.
async fn keep(
    state: &AppState,
    member_id: Uuid,
    kind: &str,
    media_type: &str,
    photo: axum::body::Bytes,
    listing: Option<Uuid>,
) -> anyhow::Result<Option<(Uuid, String, Option<String>)>> {
    let sha256 = digest(&SHA256, &photo)
        .as_ref()
        .iter()
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        });
    let bytes = i32::try_from(photo.len()).context("a photo past i32")?;
    let document_id = Uuid::now_v7();
    let object = format!("business-documents/{document_id}");
    let mut tx = state.pool.begin().await?;
    let before = kept_before(&mut tx, member_id, &sha256, listing).await?;
    let per_day = state.queries.business_documents_per_day;
    if before.is_none() && !take_an_upload(&mut tx, member_id, Some(&object), per_day).await? {
        return Ok(None);
    }
    tx.commit().await?;
    if let Some((document_id, kind)) = before {
        return Ok(Some((document_id, kind, None)));
    }

    // The photo first: a photo not kept leaves no row. One whose row is then not written goes with the next day's
    // erasure run, which finds it by the attempt.
    let deed = listing.is_some() && kind == crate::title_deed::KIND;
    let sent = async {
        state
            .files
            .keep(member_id, &object, photo.into(), media_type)
            .await?;
        if !deed {
            return Ok(None);
        }
        let (bucket, key) = state.files.location(member_id, &object)?;
        state.reader.start(&bucket, &key).await
    };
    let job = match sent.await {
        Ok(job) => job,
        Err(error) => {
            give_an_upload_back(&state.pool, member_id, "document").await;
            return Err(error);
        }
    };

    let mut tx = state.pool.begin().await?;
    let new = sqlx::query(
        "INSERT INTO member.broker_document \
         (document_id, member_id, document_type, object_key, sha256, media_type, bytes) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (member_id, sha256) DO NOTHING",
    )
    .bind(document_id)
    .bind(member_id)
    .bind(kind)
    .bind(&object)
    .bind(&sha256)
    .bind(media_type)
    .bind(bytes)
    .execute(&mut *tx)
    .await?;
    if new.rows_affected() == 0 {
        // The same file sent at the same moment was kept first: it is that document.
        let (document_id, kind) = kept_before(&mut tx, member_id, &sha256, listing)
            .await?
            .context("a document in the way of its own file is not there")?;
        tx.commit().await?;
        return Ok(Some((document_id, kind, None)));
    }
    if let Some(listing_id) = listing {
        sqlx::query("INSERT INTO member.listing_document (document_id, listing_id, textract_job) VALUES ($1, $2, $3)")
            .bind(document_id)
            .bind(listing_id)
            .bind(&job)
            .execute(&mut *tx)
            .await?;
    }
    if deed && job.is_none() {
        // Textract refused it: an unread reading.
        sqlx::query("INSERT INTO member.title_deed_reading (document_id, unread_reason) VALUES ($1, 'refused')")
            .bind(document_id)
            .execute(&mut *tx)
            .await?;
    }
    audit(
        &mut tx,
        "business.document",
        &format!("member:{member_id}"),
        &member_id.to_string(),
        &json!({ "document_id": document_id, "kind": kind }),
    )
    .await?;
    tx.commit().await?;
    Ok(Some((document_id, kind.to_owned(), job)))
}

/// The document `member_id` kept of the file `sha256`, its id and kind: one row a file (unique by member and hash).
/// For another `listing` it is that document there too, read once.
async fn kept_before(
    tx: &mut sqlx::PgConnection,
    member_id: Uuid,
    sha256: &str,
    listing: Option<Uuid>,
) -> sqlx::Result<Option<(Uuid, String)>> {
    let before: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT document_id, document_type FROM member.broker_document WHERE member_id = $1 AND sha256 = $2",
    )
    .bind(member_id)
    .bind(sha256)
    .fetch_optional(&mut *tx)
    .await?;
    if let (Some((document_id, _)), Some(listing_id)) = (&before, listing) {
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
    }
    Ok(before)
}

/// 직원이 회원의 서류(올린 위임장·인감증명서, 옛 공짱에서 가져온 서류)를 본다: 최신 20장, 각 사진을 5분 동안 여는 서명 링크. 볼 때마다 감사한다.
#[utoipa::path(
    get,
    path = "/v1/staff/members/{member_id}/business-documents",
    operation_id = "staffMemberBusinessDocuments",
    responses(
        (status = 200, description = "그 회원의 서류들, 최신 것 먼저.", body = [contract::StaffBusinessDocument]),
        (status = 404, description = "그런 회원이 없거나 탈퇴했다."),
    )
)]
pub(crate) async fn staff_list(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(member_id): Path<Uuid>,
) -> Answer<Json<Vec<Value>>> {
    let documents = staff_documents(&state, &caller.staff_id, member_id).await?;
    Ok(Json(documents.ok_or(Reason::NoSuchMember)?))
}

/// `member_id`'s newest 20 documents as `staff` see them; `None` when they are no member now.
async fn staff_documents(
    state: &AppState,
    staff: &str,
    member_id: Uuid,
) -> anyhow::Result<Option<Vec<Value>>> {
    let mut reads = state.pool.acquire().await?;
    if !is_member(&mut reads, member_id).await? {
        return Ok(None);
    }
    let rows: Vec<(String, Value)> = sqlx::query_as(
        "SELECT object_key, jsonb_build_object('document_id', document_id, 'document_type', document_type, \
         'media_type', media_type, 'recorded_at', recorded_at) FROM member.broker_document WHERE member_id = $1 \
         ORDER BY recorded_at DESC, document_id DESC LIMIT 20",
    )
    .bind(member_id)
    .fetch_all(&mut *reads)
    .await?;
    // Signing a link may wait for our credentials: no connection waits with it.
    drop(reads);
    let lasts = std::time::Duration::from_secs(VIEW_SECONDS);
    let expires_at = chrono::Utc::now() + lasts;
    let mut documents = Vec::with_capacity(rows.len());
    for (object, mut document) in rows {
        document["url"] = json!(state.files.view_url(member_id, &object, lasts).await?);
        document["url_expires_at"] = json!(expires_at);
        documents.push(document);
    }
    let shown: Vec<&Value> = documents.iter().map(|d| &d["document_id"]).collect();
    let mut tx = state.pool.begin().await?;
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
