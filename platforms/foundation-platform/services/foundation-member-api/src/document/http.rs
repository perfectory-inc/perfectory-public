//! The routes of papers staff look at.

use std::collections::BTreeSet;

use axum::extract::State as Extracted;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use service_shell::{Caller, Json, Page, PageQuery, Path, Query, Staff};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{store, Field, Kind, Masking, MaskingWait, State, UnreadReason};
use crate::{refusal::Reason, staff::looked, Answer, AppState};

/// 직원 목록의 거르기.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StaffDocumentFilter {
    /// `attention` 은 볼 것만: 읽지 못함, 일부 못 읽음, 직원이 번호를 가려야 함. 없으면 `attention`, 신청이나 매물을 주면 `all`.
    #[param(inline)]
    pub show: Option<Show>,
    /// 갈래.
    #[param(inline)]
    pub kind: Option<Kind>,
    /// 읽은 상태.
    #[param(inline)]
    pub state: Option<State>,
    /// 이 신청에 낸 서류만.
    pub claim_id: Option<Uuid>,
    /// 이 매물에 붙은 서류만.
    pub listing_id: Option<Uuid>,
    /// 이날부터 올린 것(서울 날짜).
    pub from: Option<NaiveDate>,
    /// 이날까지 올린 것(서울 날짜).
    pub to: Option<NaiveDate>,
}

/// 무엇을 보일지.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    /// 볼 것만.
    Attention,
    /// 전부.
    All,
}

/// 직원이 보는 서류의 한 쪽.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StaffDocumentPage {
    /// 서류들, 새것부터.
    #[serde(flatten)]
    pub page: Page<StaffDocumentRow>,
    /// 볼 것의 수. `show=attention` 의 줄과 같은 조건으로 센다. 첫 쪽에만 있다.
    #[schema(required = true)]
    pub attention: Option<i64>,
    /// 최근 30일에 올린 서류를 갈래마다 지금 상태로 센 것. 첫 쪽에만 있다.
    #[schema(required = true)]
    pub last_30_days: Option<Vec<KindCount>>,
}

/// 한 갈래의 수.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema)]
pub struct KindCount {
    /// 갈래.
    pub kind: Kind,
    /// 다 읽음.
    pub read: i64,
    /// 일부 못 읽음.
    pub partly_read: i64,
    /// 읽지 못함.
    pub failed: i64,
}

/// 직원이 보는 서류 한 줄. 서류에서 읽은 값은 싣지 않는다.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct StaffDocumentRow {
    /// 서류 id.
    pub document_id: Uuid,
    /// 갈래.
    pub kind: Kind,
    /// 올린 때.
    pub recorded_at: DateTime<Utc>,
    /// 올린 회원 id.
    pub member_id: Uuid,
    /// 올린 회원의 이름. 회원 정보에 이름이 없으면 null.
    #[schema(required = true)]
    pub member_name: Option<String>,
    /// 읽은 상태.
    pub state: State,
    /// 읽지 못한 까닭. `failed` 일 때만 있다.
    #[schema(required = true)]
    pub reason: Option<UnreadReason>,
    /// 읽어야 하는데 못 읽은 칸의 이름. `partly_read` 일 때만 있다.
    pub unread_fields: Vec<Field>,
    /// 주민등록번호를 가렸는지.
    pub masking: Masking,
    /// 직원이 가려야 하는 까닭. `masking` 이 `waiting` 일 때만 있다.
    #[schema(required = true)]
    pub masking_waits_for: Option<MaskingWait>,
    /// 이 서류를 낸 신청들.
    pub claim_ids: Vec<Uuid>,
    /// 이 서류가 붙은 매물들.
    pub listing_ids: Vec<Uuid>,
}

/// 직원이 연 서류 하나. 볼 때마다 감사 기록 하나를 남긴다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StaffDocument {
    /// 목록의 줄.
    #[serde(flatten)]
    pub row: StaffDocumentRow,
    /// 쪽마다 그림을 여는 링크. 가리는 중이거나 열리지 않는 파일이면 비어 있다.
    pub pages: Vec<String>,
    /// 링크가 끝나는 때.
    pub url_expires_at: DateTime<Utc>,
    /// 갈래가 읽는 칸마다 한 줄. 못 읽은 칸도 있다. 업태·종목·대표자·소유자는 값마다 한 줄.
    pub fields: Vec<FieldRead>,
    /// 지금까지 읽은 기록, 새것부터.
    pub history: Vec<ReadingRow>,
    /// 오늘 이 서류를 더 다시 읽을 수 있는 횟수.
    pub reads_left_today: u8,
}

/// 읽은 칸 하나와, 다른 곳의 값과 견준 결과.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct FieldRead {
    /// 칸.
    pub field: Field,
    /// 읽었는지.
    pub read: bool,
    /// 읽은 값. 못 읽었으면 null. 읽었는데 null 이면 값을 보관하지 않는 칸(등기부 소유자의 이름)이다.
    #[schema(required = true)]
    pub text: Option<String>,
    /// 신뢰도(0~100). 못 읽었으면 null.
    #[schema(required = true)]
    pub confidence: Option<f32>,
    /// 읽은 자리. 못 읽었으면 null.
    #[schema(required = true)]
    pub region: Option<PageRegion>,
    /// 견준 것들. 견줄 것이 없으면 비어 있다.
    pub compared: Vec<Compared>,
}

/// 쪽 위의 자리. 쪽의 너비와 높이에 대한 비율이고 왼쪽 위가 0,0 이다.
#[derive(Clone, Copy, Debug, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PageRegion {
    /// 쪽, 1부터.
    #[schema(minimum = 1)]
    pub page: u16,
    /// 왼쪽 끝.
    #[schema(minimum = 0, maximum = 1)]
    pub left: f32,
    /// 위 끝.
    #[schema(minimum = 0, maximum = 1)]
    pub top: f32,
    /// 너비.
    #[schema(minimum = 0, maximum = 1)]
    pub width: f32,
    /// 높이.
    #[schema(minimum = 0, maximum = 1)]
    pub height: f32,
}

/// 견준 것 하나. 저장하지 않고 볼 때 견준다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Compared {
    /// 무엇과.
    pub with: ComparedWith,
    /// 견준 신청이나 매물의 id. 없으면 null.
    #[schema(required = true)]
    pub id: Option<Uuid>,
    /// 결과.
    pub result: ComparisonResult,
    /// `unknown` 의 까닭.
    #[schema(required = true)]
    pub why: Option<UnknownWhy>,
}

/// 읽은 값을 견준 상대.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComparedWith {
    /// 국세청이 맞다고 한 신청의 값.
    Claim,
    /// 매물의 장소.
    ListingPlace,
    /// 올린 회원이 본인인증한 이름.
    Lister,
    /// 국세청이 맞다고 한 대표(법인이면 법인등록번호).
    Representative,
    /// 위임장에서 맡긴 사람.
    Principal,
    /// 발급 3개월 안.
    IssuedWithin,
}

/// 견준 결과.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonResult {
    /// 같다.
    Same,
    /// 다르다.
    Different,
    /// 알 수 없다.
    Unknown,
}

/// 견줄 수 없는 까닭.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnknownWhy {
    /// 읽은 주소를 장소로 놓는 중이다.
    BeingPlaced,
    /// 읽은 주소를 장소로 놓지 못했다.
    NotPlaced,
    /// 매물의 장소가 아직 없다.
    ListingNotPlaced,
    /// 회원의 본인인증이 없다.
    NotVerified,
    /// 국세청이 맞다고 한 신청이 없다.
    NotConfirmed,
    /// 견줄 위임장이 없다.
    NoPowerOfAttorney,
}

/// 읽은 한 번.
#[derive(Clone, Copy, Debug, Serialize, ToSchema)]
pub struct ReadingRow {
    /// 읽기 id.
    pub reading_id: Uuid,
    /// 시작한 때.
    pub recorded_at: DateTime<Utc>,
    /// 결과.
    pub state: State,
    /// 읽지 못한 까닭.
    #[schema(required = true)]
    pub reason: Option<UnreadReason>,
    /// 다시 읽게 하거나 가린 직원. 올릴 때 저절로 읽었으면 null.
    #[schema(required = true)]
    pub made_by_staff_id: Option<String>,
}

/// 직원이 올라온 서류들을 본다, 새것부터. 신청이나 매물에 아직 쓰이지 않은 것도 나오고, 탈퇴한 회원의 것과 지운 것은 나오지 않는다. 회원의 이름이 나오므로 볼 때마다 감사 기록 하나를 남긴다.
#[utoipa::path(
    get,
    path = "/v1/staff/documents",
    operation_id = "staffDocuments",
    params(StaffDocumentFilter, PageQuery),
    responses((status = 200, description = "서류 한 쪽.", body = StaffDocumentPage))
)]
pub(crate) async fn staff_list(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Staff>,
    Query(filter): Query<StaffDocumentFilter>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<StaffDocumentPage>> {
    let after = page.after()?;
    let rows = store::list(&state.pool, &*state.vault, &filter, after, &page).await?;
    let shown = page.page(rows, |row| row.document_id);
    let (attention, last_30_days) = if after.is_none() {
        let (attention, kinds) = store::counts(&state.pool).await?;
        (Some(attention), Some(kinds))
    } else {
        (None, None)
    };
    if !shown.items.is_empty() {
        let members: BTreeSet<Uuid> = shown.items.iter().map(|row| row.member_id).collect();
        let seen = json!({ "filter": filter, "member_ids": members });
        let (staff, action) = (&caller.staff_id, "staff.documents_read");
        looked(&state.pool, staff, action, "documents", &seen).await?;
    }
    Ok(Json(StaffDocumentPage {
        page: shown,
        attention,
        last_30_days,
    }))
}

/// 직원이 서류 하나를 연다.
#[utoipa::path(
    get,
    path = "/v1/staff/documents/{document_id}",
    operation_id = "staffDocument",
    responses(
        (status = 200, description = "서류.", body = StaffDocument),
        (status = 404, description = "그런 서류가 없거나 지웠다."),
    )
)]
pub(crate) async fn staff_one(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Staff>,
    Path(document_id): Path<Uuid>,
) -> Answer<Json<StaffDocument>> {
    let store::Opened {
        row,
        object,
        masking,
        fields,
        history,
    } = store::one(&state.pool, &*state.vault, document_id)
        .await?
        .ok_or(Reason::NoSuchDocument)?;
    let (pages, url_expires_at) = state.papers.links(row.member_id, &object, masking).await?;
    let seen = json!({ "document_ids": [document_id] });
    let (staff, action) = (&caller.staff_id, "staff.document_view");
    looked(
        &state.pool,
        staff,
        action,
        &row.member_id.to_string(),
        &seen,
    )
    .await?;
    Ok(Json(StaffDocument {
        row,
        pages,
        url_expires_at,
        fields,
        history,
        reads_left_today: 0,
    }))
}
