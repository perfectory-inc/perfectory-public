//! What an office or a business did with its listings: every version, who wrote it and as what, for its representative
//! alone.

use axum::{extract::State as Shared, http::StatusCode};
use chrono::{DateTime, Utc};
use serde::Serialize;
use service_shell::{Caller, Json, Member, Page, PageQuery, Path, Problem, Query};
use sqlx::QueryBuilder;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    listing::state::{PublicationWord, Revision},
    members::Seat,
    refusal::Reason,
    Answer, AppState,
};

/// 매물의 한 판.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct ListingActivity {
    /// 매물.
    listing_id: Uuid,
    /// 판.
    version: i32,
    /// 한 일(`create`, `edit`, `submit`, `close` …). 이 기록 전의 판은 null.
    #[schema(required = true)]
    action: Option<String>,
    /// 쓴 회원. 직원과 시스템이 쓴 판과 이 기록 전의 판은 null.
    #[schema(required = true)]
    written_by: Option<Uuid>,
    /// 무엇으로 썼나: `representative`, `broker`, `assistant`, `business`, `staff`, `system`. 이 기록 전의 판은 null.
    #[schema(required = true)]
    written_as: Option<String>,
    /// 이 판이 남긴 것: 밖에 나와 있나.
    publication: PublicationWord,
    /// 고치는 중인 것.
    revision: Revision,
    /// 쓴 때.
    recorded_at: DateTime<Utc>,
}

/// The version a page starts after, `<listing id>.<version>`: a listing's versions are many.
fn after(token: &str) -> Option<(Uuid, i32)> {
    let (listing_id, version) = token.split_once('.')?;
    Some((listing_id.parse().ok()?, version.parse().ok()?))
}

/// 사무소나 사업자의 매물에 누가 무엇을 했나. 마지막에 한 일부터. 그 대표만 본다.
#[utoipa::path(
    get,
    path = "/v1/organizations/{organization_id}/listing-activity",
    operation_id = "listingActivity",
    params(("organization_id" = Uuid, Path, description = "사무소나 사업자."), PageQuery),
    responses((status = 200, description = "한 쪽.", body = Page<ListingActivity>))
)]
pub async fn activity(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<Uuid>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<Page<ListingActivity>>> {
    let start = page
        .page_token
        .as_deref()
        .map(|token| {
            after(token).ok_or_else(|| {
                Problem::new(
                    StatusCode::BAD_REQUEST,
                    "bad_page_token",
                    "앞 쪽이 준 page_token 이 아닙니다.",
                )
            })
        })
        .transpose()?;
    let mut reads = state.pool.acquire().await?;
    let seat = Seat::of(&mut reads, caller.member_id, organization_id).await?;
    if seat.is_none_or(|seat| seat.role != "representative") {
        return Err(Reason::NotTheirOrganization.into());
    }
    let mut sql = QueryBuilder::new(
        "SELECT listing_id, version, action, written_by, written_as, publication, revision, recorded_at \
         FROM listing.listing_version WHERE organization_id = ",
    );
    sql.push_bind(organization_id);
    if let Some((listing_id, version)) = start {
        sql.push(" AND (recorded_at, listing_id, version) < (SELECT t.recorded_at, t.listing_id, t.version \
                  FROM listing.listing_version t WHERE t.listing_id = ")
            .push_bind(listing_id)
            .push(" AND t.version = ")
            .push_bind(version)
            .push(")");
    }
    sql.push(" ORDER BY recorded_at DESC, listing_id DESC, version DESC LIMIT ")
        .push_bind(page.read());
    let rows: Vec<ListingActivity> = sql.build_query_as().fetch_all(&mut *reads).await?;
    let mut page = page.page(rows, |row| row.listing_id);
    page.next_page_token = page
        .next_page_token
        .and_then(|_| page.items.last())
        .map(|row| format!("{}.{}", row.listing_id, row.version));
    Ok(Json(page))
}
