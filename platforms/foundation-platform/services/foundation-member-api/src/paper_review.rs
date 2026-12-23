//! The papers staff paint themselves.
//!
//! One the reader did not take, or that may still show a resident registration number, waits here until staff draw a
//! box over each one's last six digits ([`crate::papers`]). They may do so of a painted paper too, when they see one
//! left. Until then nothing is decided on it: neither the claim nor the listing it is for.

use std::collections::BTreeMap;

use axum::{extract::State, http::StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{Caller, Json, Path, Staff};
use uuid::Uuid;

use crate::papers::{self, open, page_name, Area};
use crate::staff::looked;
use crate::{audit, contract, refusal::Reason, Answer, AppState};

/// The most boxes a paper takes at once.
const MOST_BOXES: usize = 200;

/// The body of a painting (`StaffPaperMask`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffPaperMask {
    /// What to paint over; nothing when the paper shows no number.
    boxes: Vec<PaperBox>,
}

/// One box on a page, as ratios of the page's width and height.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PaperBox {
    page: i16,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

impl PaperBox {
    /// Whether it is on one of `pages` pages.
    fn is_on(&self, pages: i16) -> bool {
        let ratio = 0.0..=1.0;
        (1..=pages).contains(&self.page)
            && ratio.contains(&self.left)
            && ratio.contains(&self.top)
            && self.width > 0.0
            && ratio.contains(&self.width)
            && self.height > 0.0
            && ratio.contains(&self.height)
    }

    /// Its corners.
    fn shape(&self) -> [(f32, f32); 4] {
        let (right, bottom) = (self.left + self.width, self.top + self.height);
        [
            (self.left, self.top),
            (right, self.top),
            (right, bottom),
            (self.left, bottom),
        ]
    }
}

/// Every paper of the members who have not left, with its newest masking.
fn every_paper() -> String {
    format!(
        "(SELECT d.document_id AS paper_id, false AS certificate, d.member_id, d.document_type AS kind, d.object_key, \
                 d.recorded_at, k.pages, k.waits_for FROM member.broker_document d {} \
          UNION ALL \
          SELECT c.certificate_id, true, c.member_id, 'business_certificate', c.object_key, c.recorded_at, k.pages, \
                 k.waits_for FROM member.business_certificate c {}) p \
         JOIN member.member_current v ON v.member_id = p.member_id AND v.left_at IS NULL",
        papers::newest("document_id", "d.document_id"),
        papers::newest("certificate_id", "c.certificate_id"),
    )
}

/// 직원이 가려야 하는 서류들: 기계가 못 읽었거나 주민등록번호를 다 가렸는지 확신하지 못한 것, 오래된 것부터 20장. 각 쪽을 5분 동안 여는 서명 링크가 있고, 그 쪽은 아직 가려지지 않았다. 볼 때마다 감사한다.
#[utoipa::path(
    get,
    path = "/v1/staff/papers",
    operation_id = "staffWaitingPapers",
    responses(
        (status = 200, description = "가려야 하는 서류들.", body = [contract::StaffWaitingPaper]),
    )
)]
pub async fn staff_waiting(
    State(state): State<AppState>,
    caller: Caller<Staff>,
) -> Answer<Json<Vec<Value>>> {
    let rows: Vec<(Uuid, String, i16, Value)> = sqlx::query_as(&format!(
        "SELECT p.member_id, p.object_key, p.pages, jsonb_build_object('paper_id', p.paper_id, \
         'member_id', p.member_id, 'kind', p.kind, 'recorded_at', p.recorded_at, 'waits_for', p.waits_for) \
         FROM {} WHERE p.waits_for IS NOT NULL ORDER BY p.recorded_at, p.paper_id LIMIT 20",
        every_paper()
    ))
    .fetch_all(&state.pool)
    .await?;
    let mut waiting = Vec::with_capacity(rows.len());
    for (member_id, object, pages, mut card) in rows {
        state
            .papers
            .shown(member_id, &object, Some((pages, true)), &mut card)
            .await?;
        waiting.push(card);
    }
    let shown: Vec<&Value> = waiting.iter().map(|card| &card["paper_id"]).collect();
    let seen = json!({ "paper_ids": shown });
    let (staff, action) = (&caller.staff_id, "staff.papers_read");
    looked(&state.pool, staff, action, "papers", &seen).await?;
    Ok(Json(waiting))
}

/// 직원이 서류에 상자를 그려 까맣게 칠한다. 칠한 쪽만 보관되고 칠하기 전 쪽은 바로 지워진다. 보이는 주민등록번호가 없으면 상자 없이 보낸다. 이미 가린 서류에도 더 칠할 수 있다. 감사 기록 하나를 쓴다.
#[utoipa::path(
    post,
    path = "/v1/staff/papers/{paper_id}/mask",
    operation_id = "staffMaskPaper",
    request_body = contract::StaffPaperMask,
    responses(
        (status = 204, description = "칠했다. 칠하기 전 쪽은 남지 않는다."),
        (status = 404, description = "그런 서류가 없거나, 아직 기계가 읽는 중이거나, 회원이 탈퇴했다."),
        (status = 409, description = "다른 직원이 지금 가리는 중이다."),
        (status = 422, description = "상자가 그 서류의 쪽 안에 있지 않거나 너무 많다."),
    )
)]
pub async fn staff_mask(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(paper_id): Path<Uuid>,
    Json(StaffPaperMask { boxes }): Json<StaffPaperMask>,
) -> Answer<StatusCode> {
    // One painting of a paper at a time: two at once would each keep a page without the other's boxes. So this alone holds
    // the store's connection while the pages are painted and kept, as long as the request may take.
    let mut tx = state.pool.begin().await?;
    let (ours, _): (bool, String) = sqlx::query_as(
        "SELECT pg_try_advisory_xact_lock(hashtextextended('paper:' || $1::text, 0)), \
         set_config('idle_in_transaction_session_timeout', '150s', true)",
    )
    .bind(paper_id)
    .fetch_one(&mut *tx)
    .await?;
    if !ours {
        return Err(Reason::PaperBusy.into());
    }
    let paper: Option<(bool, Uuid, String, i16)> = sqlx::query_as(&format!(
        "SELECT p.certificate, p.member_id, p.object_key, p.pages FROM {} \
         WHERE p.paper_id = $1 AND p.pages IS NOT NULL",
        every_paper()
    ))
    .bind(paper_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (certificate, member_id, object, pages) = paper.ok_or(Reason::NoSuchPaper)?;
    if boxes.len() > MOST_BOXES || !boxes.iter().all(|one| one.is_on(pages)) {
        return Err(Reason::PaperBoxes.into());
    }
    let mut shapes: BTreeMap<i16, Vec<_>> = BTreeMap::new();
    for one in &boxes {
        shapes.entry(one.page).or_default().push(one.shape());
    }
    for page in 1..=pages {
        let on_it = shapes.remove(&page).unwrap_or_default();
        paint(
            &state,
            member_id,
            &page_name(&object, usize::try_from(page).map_err(anyhow::Error::from)?),
            on_it,
        )
        .await?;
    }
    let (document_id, certificate_id) = if certificate {
        (None, Some(paper_id))
    } else {
        (Some(paper_id), None)
    };
    sqlx::query(
        "INSERT INTO member.paper_masking (masking_id, document_id, certificate_id, pages, staff_subject) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(Uuid::now_v7())
    .bind(document_id)
    .bind(certificate_id)
    .bind(pages)
    .bind(&caller.staff_id)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        "staff.paper_mask",
        &format!("staff:{}", caller.staff_id),
        &member_id.to_string(),
        &json!({ "paper_id": paper_id, "boxes": boxes.len() }),
    )
    .await?;
    // Before it is written down as painted: a paper that says so has no unpainted page anywhere. One this fails after
    // still waits, and is painted again from the pages kept.
    let papers = &state.papers.store;
    papers
        .delete(Area::Waiting, member_id, Some(&object))
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Paints `shapes` over `member_id`'s page `name`, the unpainted one while there is one, and keeps it.
async fn paint(
    state: &AppState,
    member_id: Uuid,
    name: &str,
    shapes: Vec<[(f32, f32); 4]>,
) -> anyhow::Result<()> {
    let papers = &state.papers.store;
    let waiting = papers.get(Area::Waiting, member_id, name).await?;
    if waiting.is_none() && shapes.is_empty() {
        return Ok(());
    }
    let page = match waiting {
        Some(page) => page,
        None => papers
            .get(Area::Kept, member_id, name)
            .await?
            .ok_or_else(|| anyhow::anyhow!("a page of a paper is not there"))?,
    };
    let painted = if shapes.is_empty() {
        page
    } else {
        tokio::task::spawn_blocking(move || {
            let mut pixels = open::pixels(&page)?;
            papers::numbers::paint(&mut pixels, &shapes);
            open::jpeg(&pixels)
        })
        .await??
    };
    papers.put(Area::Kept, member_id, name, painted).await
}
