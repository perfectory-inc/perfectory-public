//! A member uploads a paper: it is kept as it came until the service reads and paints it ([`super::read`]).
//!
//! Its row is written before its file, so a file whose upload broke off is found by it and goes with it
//! ([`crate::erasure`]). No transaction waits for the file.

use std::time::Duration;

use anyhow::Context as _;
use axum::http::{header::CONTENT_TYPE, HeaderMap};
use serde_json::json;
use service_shell::Problem;
use sqlx::PgConnection;
use uuid::Uuid;

use super::{
    http::Upload,
    read::{most_pages, RULES},
    sha256, store, Kind, Statement,
};
use crate::{audit, papers::Area, refusal::Reason, Answer, AppState};

/// The most a file may be: the reader's limit for one page.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
/// What we open.
pub const MEDIA_TYPES: [&str; 3] = ["image/jpeg", "image/png", "application/pdf"];
/// How long a file may take to open, inside its request.
const OPENS_WITHIN: Duration = Duration::from_secs(60);

/// The type a request's body says it is, one of [`MEDIA_TYPES`].
fn media_type(headers: &HeaderMap) -> Result<&'static str, Reason> {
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

/// Whether the newest event of `listing_id` names `member_id` its owner.
async fn is_theirs(
    reads: &mut PgConnection,
    member_id: Uuid,
    listing_id: Uuid,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT coalesce((SELECT owner_member_id = $2 FROM member.listing_event WHERE listing_id = $1::text \
         ORDER BY version DESC LIMIT 1), false)",
    )
    .bind(listing_id)
    .bind(member_id)
    .fetch_one(reads)
    .await
}

async fn attach(
    tx: &mut PgConnection,
    document_id: Uuid,
    listing_id: Option<Uuid>,
) -> sqlx::Result<()> {
    let Some(listing_id) = listing_id else {
        return Ok(());
    };
    sqlx::query(
        "INSERT INTO member.listing_document (document_id, listing_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(document_id)
    .bind(listing_id)
    .execute(tx)
    .await
    .map(|_| ())
}

/// Keeps that `member_id` said `statement` of the paper `document_id` they handed in.
async fn stated(
    tx: &mut PgConnection,
    member_id: Uuid,
    document_id: Uuid,
    statement: Option<Statement>,
) -> sqlx::Result<()> {
    let Some(words) = statement else {
        return Ok(());
    };
    sqlx::query(
        "INSERT INTO member.paper_statement (document_id, member_id, words) VALUES ($1, $2, $3)",
    )
    .bind(document_id)
    .bind(member_id)
    .bind(words)
    .execute(tx)
    .await
    .map(|_| ())
}

/// The paper `member_id` kept of the file `sha256` as `kind`, read again when other rules read it: the same file is
/// neither kept twice nor counted twice.
async fn kept_before(
    tx: &mut PgConnection,
    member_id: Uuid,
    kind: Kind,
    sha256: &str,
) -> sqlx::Result<Option<Uuid>> {
    let before: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT d.document_id, r.finished_at IS NOT NULL AND r.rules IS DISTINCT FROM $4 \
         FROM member.document d \
         LEFT JOIN LATERAL (SELECT finished_at, rules FROM member.document_reading \
              WHERE document_id = d.document_id AND done_by = 'machine' \
              ORDER BY recorded_at DESC, reading_id DESC LIMIT 1) r ON true \
         WHERE d.member_id = $1 AND d.kind = $2 AND d.sha256 = $3 AND d.stored_at IS NOT NULL \
         ORDER BY d.recorded_at DESC LIMIT 1",
    )
    .bind(member_id)
    .bind(kind)
    .bind(sha256)
    .bind(&*RULES)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((document_id, read_otherwise)) = before else {
        return Ok(None);
    };
    // Staff painting it now leave it as it reads.
    if read_otherwise && store::hold(tx, document_id).await? {
        store::ask_to_read(tx, document_id, None).await?;
    }
    Ok(Some(document_id))
}

/// Takes one more upload of `member_id`'s day, or none is left: the certificates of a day are counted apart from the other
/// papers. One that never came to be kept, refused or failed, counts only while it may still be on its way.
async fn has_room(
    tx: &mut PgConnection,
    member_id: Uuid,
    kind: Kind,
    per_day: i64,
) -> sqlx::Result<bool> {
    let today: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM member.document \
         WHERE member_id = $1 AND source = 'upload' AND (kind = 'business_certificate') = $2 \
           AND recorded_at > now() - interval '1 day' \
           AND (stored_at IS NOT NULL OR recorded_at > now() - interval '5 minutes')",
    )
    .bind(member_id)
    .bind(kind == Kind::BusinessCertificate)
    .fetch_one(tx)
    .await?;
    Ok(today < per_day)
}

/// Keeps `file` as `member_id`'s paper `to` says: its id, or that of the same file kept before.
///
/// # Errors
/// The file is refused, the member uploaded as many as they may in a day, or the store fails.
pub(crate) async fn upload(
    state: &AppState,
    member_id: Uuid,
    to: Upload,
    headers: &HeaderMap,
    file: &[u8],
) -> Answer<Uuid> {
    let Upload {
        kind,
        listing_id,
        statement,
    } = to;
    if kind == Kind::Other {
        return Err(Reason::DocumentKind.into());
    }
    if kind == Kind::TitleDeed && listing_id.is_none() {
        return Err(Reason::DocumentListing.into());
    }
    if kind.gives_power() != statement.is_some() {
        return Err(Reason::PaperStatement.into());
    }
    let media_type = media_type(headers)?;
    if file.is_empty() {
        return Err(Reason::PhotoEmpty.into());
    }
    let queries = &state.queries;
    let per_day = if kind == Kind::BusinessCertificate {
        queries.certificates_per_day
    } else {
        queries.business_documents_per_day
    };
    let sha256 = sha256(file);
    let document_id = Uuid::now_v7();
    let name = format!("documents/{document_id}");

    let mut tx = state.pool.begin().await?;
    // One of a member's uploads at a time, so those sent together are counted too.
    crate::membership::store::hold(&mut tx, member_id).await?;
    if let Some(listing_id) = listing_id {
        if !is_theirs(&mut tx, member_id, listing_id).await? {
            return Err(Reason::DocumentListing.into());
        }
    }
    if let Some(before) = kept_before(&mut tx, member_id, kind, &sha256).await? {
        attach(&mut tx, before, listing_id).await?;
        stated(&mut tx, member_id, before, statement).await?;
        tx.commit().await?;
        return Ok(before);
    }
    if !has_room(&mut tx, member_id, kind, per_day).await? {
        return Err(Reason::TooManyUploads.into());
    }
    sqlx::query(
        "INSERT INTO member.document (document_id, member_id, kind, object_key, sha256, media_type, bytes) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(document_id)
    .bind(member_id)
    .bind(kind)
    .bind(&name)
    .bind(&sha256)
    .bind(media_type)
    .bind(i32::try_from(file.len()).context("a file past i32")?)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let sent = async {
        // Only looked at: its pages are drawn when it is read.
        let Some(opened) = state.papers.opener.open(file, 0, OPENS_WITHIN).await? else {
            return Ok(Some(Reason::PhotoUnreadable));
        };
        if opened.count > most_pages(queries, kind) {
            return Ok(Some(Reason::TooManyPages));
        }
        state
            .papers
            .store
            .put(Area::Arriving, member_id, &name, file.to_vec())
            .await?;
        anyhow::Ok(None)
    };
    if let Some(refused) = sent.await.map_err(Problem::unavailable)? {
        return Err(refused.into());
    }

    let mut tx = state.pool.begin().await?;
    sqlx::query("UPDATE member.document SET stored_at = now() WHERE document_id = $1")
        .bind(document_id)
        .execute(&mut *tx)
        .await?;
    store::ask_to_read(&mut tx, document_id, None).await?;
    attach(&mut tx, document_id, listing_id).await?;
    stated(&mut tx, member_id, document_id, statement).await?;
    audit(
        &mut tx,
        "document.upload",
        &format!("member:{member_id}"),
        &member_id.to_string(),
        &json!({ "document_id": document_id, "kind": kind }),
    )
    .await?;
    tx.commit().await?;
    Ok(document_id)
}
