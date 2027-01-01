//! Staff paint a paper themselves: one the machine did not take or that may still show a number, or one they see a
//! number left on.

use std::collections::BTreeMap;

use foundation_shared_kernel::{DocumentId, DocumentReadingId, MemberId};
use serde_json::json;
use sqlx::PgConnection;

use super::{http::PageRegion, store};
use crate::{
    audit,
    papers::{self, open, page_name, Area},
    refusal::Reason,
    Answer, AppState,
};

/// The most regions a paper takes at once.
const MOST: usize = 200;

/// Whether `region` is on one of `pages` pages.
fn is_on(region: &PageRegion, pages: u16) -> bool {
    let ratio = 0.0..=1.0;
    (1..=pages).contains(&region.page)
        && ratio.contains(&region.left)
        && ratio.contains(&region.top)
        && region.width > 0.0
        && ratio.contains(&region.width)
        && region.height > 0.0
        && ratio.contains(&region.height)
}

/// The corners of `region`.
fn shape(region: &PageRegion) -> [(f32, f32); 4] {
    let (right, bottom) = (region.left + region.width, region.top + region.height);
    [
        (region.left, region.top),
        (right, region.top),
        (right, bottom),
        (region.left, bottom),
    ]
}

/// Paints `regions` over the paper `document_id`, for the staff member `staff_id`: its painted pages alone are kept.
///
/// # Errors
/// No such paper, one not read yet or being painted or read now, a region off its pages, or a store fails.
pub(super) async fn paint(
    state: &AppState,
    document_id: DocumentId,
    regions: &[PageRegion],
    staff_id: &str,
) -> Answer<()> {
    // One painting of a paper at a time: two at once would each keep a page without the other's regions. So this alone
    // holds the store's connection while the pages are painted and kept, as long as the request may take.
    let mut tx = state.pool.begin().await?;
    let painted = paint_in(&mut tx, state, document_id, regions, staff_id).await;
    store::let_go(tx, painted).await
}

/// [`paint`], in `tx`.
async fn paint_in(
    tx: &mut PgConnection,
    state: &AppState,
    document_id: DocumentId,
    regions: &[PageRegion],
    staff_id: &str,
) -> Answer<()> {
    if !store::hold(tx, document_id).await? {
        return Err(Reason::PaperBusy.into());
    }
    sqlx::query("SET LOCAL idle_in_transaction_session_timeout = '150s'")
        .execute(&mut *tx)
        .await?;
    // Held until the pages are kept, so the machine passes a reading that waits and reads what is painted here.
    let being_read: Option<bool> = sqlx::query_scalar(
        "SELECT coalesce(started_at > now() - interval '5 minutes', false) FROM member.document_reading \
         WHERE document_id = $1 AND finished_at IS NULL FOR UPDATE",
    )
    .bind(document_id)
    .fetch_optional(&mut *tx)
    .await?;
    if being_read == Some(true) {
        return Err(Reason::PaperBusy.into());
    }
    let paper: Option<(MemberId, String, i16)> = sqlx::query_as(
        "SELECT d.member_id, d.object_key, r.pages FROM member.document d \
         JOIN member.member v ON v.member_id = d.member_id AND v.left_at IS NULL \
         JOIN LATERAL (SELECT pages FROM member.document_reading \
              WHERE document_id = d.document_id AND finished_at IS NOT NULL \
              ORDER BY finished_at DESC, reading_id DESC LIMIT 1) r ON r.pages > 0 \
         WHERE d.document_id = $1",
    )
    .bind(document_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (member_id, name, pages) = paper.ok_or(Reason::NoSuchPaper)?;
    let last = u16::try_from(pages).map_err(anyhow::Error::from)?;
    if regions.len() > MOST || !regions.iter().all(|region| is_on(region, last)) {
        return Err(Reason::PaperBoxes.into());
    }
    let mut shapes: BTreeMap<u16, Vec<_>> = BTreeMap::new();
    for region in regions {
        shapes.entry(region.page).or_default().push(shape(region));
    }
    for page in 1..=last {
        let on_it = shapes.remove(&page).unwrap_or_default();
        paint_page(
            state,
            member_id,
            &page_name(&name, usize::from(page)),
            on_it,
        )
        .await?;
    }
    sqlx::query(
        "INSERT INTO member.document_reading \
                (reading_id, document_id, done_by, by_staff_id, started_at, finished_at, pages, unread_fields) \
         VALUES ($1, $2, 'staff', $3, now(), now(), $4, '{}')",
    )
    .bind(DocumentReadingId::now_v7())
    .bind(document_id)
    .bind(staff_id)
    .bind(pages)
    .execute(&mut *tx)
    .await?;
    audit(
        tx,
        "staff.document_mask",
        &format!("staff:{staff_id}"),
        &member_id.to_string(),
        &json!({ "document_id": document_id, "regions": regions.len() }),
    )
    .await?;
    // Before it is written down as painted: a paper that says so has no unpainted page anywhere. One this fails after
    // still waits, and is painted again from the pages kept.
    state
        .papers
        .store
        .delete(Area::Waiting, member_id, Some(&name))
        .await?;
    Ok(())
}

/// Paints `shapes` over `member_id`'s page `name`, the unpainted one while there is one, and keeps it.
async fn paint_page(
    state: &AppState,
    member_id: MemberId,
    name: &str,
    shapes: Vec<[(f32, f32); 4]>,
) -> anyhow::Result<()> {
    let store = &state.papers.store;
    let waiting = store.get(Area::Waiting, member_id, name).await?;
    if waiting.is_none() && shapes.is_empty() {
        return Ok(());
    }
    let page = match waiting {
        Some(page) => page,
        None => store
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
    store.put(Area::Kept, member_id, name, painted).await
}
