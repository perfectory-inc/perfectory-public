//! The routes of papers: a member's own, and staff's.

use std::collections::{BTreeMap, BTreeSet};

use axum::{
    extract::State as Extracted,
    http::{HeaderMap, StatusCode},
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use service_shell::{Bytes, Caller, Json, Member, Page, PageQuery, Path, Query, Staff};
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{
    compare, mask,
    store::{self, Which},
    upload,
    values::Values,
    Field, Kind, Masking, MaskingWait, State, Statement, UnreadReason,
};
use crate::{
    audit, contract,
    identity::compact,
    refusal::Reason,
    staff::{is_member, looked, tell_of_many},
    Answer, AppState,
};

/// 올리는 서류.
#[derive(Clone, Copy, Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Upload {
    /// 갈래.
    #[param(inline)]
    pub kind: Kind,
    /// 이 서류를 붙일 나의 매물.
    pub listing_id: Option<Uuid>,
    /// 위임장과 인감증명서에만, 꼭 있다. 회원이 확인하고 누른 글의 판. `2026-12-24`: "진짜 서류이고, 서류에 적힌 분이 맡긴 일이 맞아요. 사실과 다르면 제가 법적 책임을 져요."
    #[param(inline)]
    pub statement: Option<Statement>,
}

/// 내가 올린 서류 하나. 읽기는 뒤에서 하므로 `state` 가 `waiting`·`reading` 인 동안 다시 묻는다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct MyDocument {
    /// 서류 id.
    pub document_id: Uuid,
    /// 갈래.
    pub kind: Kind,
    /// 올린 때.
    pub recorded_at: DateTime<Utc>,
    /// 읽은 상태.
    pub state: State,
    /// 읽지 못한 까닭. `failed` 일 때만 있다.
    #[schema(required = true)]
    pub reason: Option<UnreadReason>,
    /// 사업자등록증에서 읽은 값. 그 밖의 서류이거나 아직이면 null.
    #[schema(required = true)]
    pub certificate: Option<CertificateReading>,
}

/// 사업자등록증에서 읽은 값. 신청 칸을 채우는 데 쓴다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CertificateReading {
    /// 사업자등록번호 10자리.
    #[schema(required = true)]
    pub registration_number: Option<String>,
    /// 상호.
    #[schema(required = true)]
    pub trade_name: Option<String>,
    /// 대표자 이름들.
    pub representatives: Vec<String>,
    /// 참이면 "외 1명"처럼 적혀 대표 이름이 다 나오지 않았다.
    pub representatives_missing: bool,
    /// 개업일.
    #[schema(required = true)]
    pub opened_on: Option<NaiveDate>,
    /// 사업장 소재지.
    #[schema(required = true)]
    pub address: Option<String>,
    /// 업태들.
    pub sectors: Vec<String>,
    /// 종목들.
    pub items: Vec<String>,
    /// 법인등록번호 13자리.
    #[schema(required = true)]
    pub corporate_registration_number: Option<String>,
    /// 흐리게 읽힌 칸. 회원이 등록증과 맞춰 본다.
    pub unsure: Vec<Field>,
}

impl CertificateReading {
    /// What `values`, read of a certificate, fill the claim's form with; a field read with less confidence than `floor`
    /// is the member's to check.
    fn of(values: &Values, floor: f32) -> Self {
        let first = |field| values.of(field).next().map(str::to_owned);
        let every = |field| values.of(field).map(str::to_owned).collect();
        Self {
            registration_number: first(Field::RegistrationNumber),
            trade_name: first(Field::TradeName),
            representatives: every(Field::Representative),
            representatives_missing: values.representatives_missing,
            opened_on: first(Field::OpenedOn).and_then(|day| day.parse().ok()),
            address: first(Field::Address),
            sectors: every(Field::Sector),
            items: every(Field::Item),
            corporate_registration_number: first(Field::CorporateRegistrationNumber),
            unsure: values.unsure(floor),
        }
    }
}

/// 직원 목록의 거르기.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StaffDocumentFilter {
    /// `attention` 은 볼 것만: 직원이 번호를 가려야 하는 서류와, 기다리는 신청이나 심사 중인 매물에 붙었는데 읽지 못했거나 일부 못 읽은 서류. 없으면 `attention`, 신청이나 매물을 주면 `all`.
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

/// 직원이 보는 서류 한 줄. 올린 회원의 이름 말고는 이름·번호·주소와 읽은 값을 싣지 않는다.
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
    /// 읽은 값. 못 읽었으면 null.
    #[schema(required = true)]
    pub text: Option<String>,
    /// 신뢰도(0~100). 못 읽었으면 null.
    #[schema(required = true)]
    pub confidence: Option<f32>,
    /// 흐리게 읽혀 그림과 맞춰 볼 값인지.
    pub unsure: bool,
    /// 읽은 자리. 못 읽었으면 null.
    #[schema(required = true)]
    pub region: Option<PageRegion>,
    /// 견준 것들. 견줄 것이 없으면 비어 있다.
    pub compared: Vec<Compared>,
}

/// 쪽 위의 자리. 쪽의 너비와 높이에 대한 비율이고 왼쪽 위가 0,0 이다.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema)]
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
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ReadingRow {
    /// 읽기 id.
    pub reading_id: Uuid,
    /// 시작한 때.
    pub recorded_at: DateTime<Utc>,
    /// 직원이 번호를 가린 줄인지. 읽은 줄이 아니라 `state` 와 `reason` 은 보지 않는다.
    pub masked: bool,
    /// 결과.
    pub state: State,
    /// 읽지 못한 까닭.
    #[schema(required = true)]
    pub reason: Option<UnreadReason>,
    /// 다시 읽게 하거나 가린 직원. 올릴 때 저절로 읽었으면 null.
    #[schema(required = true)]
    pub made_by_staff_id: Option<String>,
}

/// 직원이 까맣게 칠할 자리들. 보이는 번호가 없으면 비어 있다.
#[derive(Clone, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MaskRegions {
    /// 칠할 자리.
    #[schema(max_items = 200)]
    pub regions: Vec<PageRegion>,
}

/// 서류 하나를 올린다. 바로 답하고 뒤에서 읽는다. 주민등록번호 뒤 여섯 자리를 칠한 그림만 보관한다. 같은 파일이면 앞의 서류를 답한다.
#[utoipa::path(
    post,
    path = "/v1/me/documents",
    operation_id = "uploadDocument",
    params(Upload),
    request_body(content(
        (inline(contract::Photo) = "image/jpeg"),
        (inline(contract::Photo) = "image/png"),
        (inline(contract::Photo) = "application/pdf"),
    )),
    responses(
        (status = 200, description = "올린 서류.", body = MyDocument),
        (status = 413, description = "10MB 를 넘는다."),
        (status = 415, description = "JPEG·PNG·PDF 가 아니다."),
        (status = 422, description = "파일이 비었거나 쪽이 너무 많거나, 매물이 이 회원의 것이 아니거나, 위임장·인감증명서에 확인이 없다."),
        (status = 429, description = "하루에 올릴 수 있는 수를 넘었다."),
    )
)]
pub(crate) async fn upload(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Member>,
    Query(to): Query<Upload>,
    headers: HeaderMap,
    Bytes(file): Bytes,
) -> Answer<Json<MyDocument>> {
    let document_id = upload::upload(&state, caller.member_id, to, &headers, &file).await?;
    Ok(Json(theirs(&state, caller.member_id, document_id).await?))
}

/// 내가 올린 서류 하나의 지금 상태와, 사업자등록증이면 읽은 값.
#[utoipa::path(
    get,
    path = "/v1/me/documents/{document_id}",
    operation_id = "myDocument",
    responses(
        (status = 200, description = "서류.", body = MyDocument),
        (status = 404, description = "그런 서류가 없다."),
    )
)]
pub(crate) async fn mine(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Member>,
    Path(document_id): Path<Uuid>,
) -> Answer<Json<MyDocument>> {
    Ok(Json(theirs(&state, caller.member_id, document_id).await?))
}

/// The paper `document_id` of `member_id` as they see it.
async fn theirs(state: &AppState, member_id: Uuid, document_id: Uuid) -> Answer<MyDocument> {
    let (kind, recorded_at, read, reason) = store::mine(&state.pool, member_id, document_id)
        .await?
        .ok_or(Reason::NoSuchDocument)?;
    let certificate =
        if kind == Kind::BusinessCertificate && matches!(read, State::Read | State::PartlyRead) {
            let vault = state.vault.as_ref();
            let values = store::values(&state.pool, vault, member_id, document_id).await?;
            let floor = state.queries.certificate_confidence_floor;
            Some(CertificateReading::of(&values, floor))
        } else {
            None
        };
    Ok(MyDocument {
        document_id,
        kind,
        recorded_at,
        state: read,
        reason,
        certificate,
    })
}

/// 직원이 올라온 서류들을 본다, 새것부터. 신청이나 매물에 아직 쓰이지 않은 것도 나오고, 탈퇴한 회원의 것과 지운 것은 나오지 않는다. 올린 회원의 이름이 나오므로 볼 때마다 감사한다.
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
    Ok(Json(seen(&state, document_id, &caller.staff_id).await?))
}

/// The paper `document_id` opened by the staff member `staff_id`, their look audited.
async fn seen(state: &AppState, document_id: Uuid, staff_id: &str) -> Answer<StaffDocument> {
    let one = opened(state, Which::One(document_id)).await?.pop();
    let one = one.ok_or(Reason::NoSuchDocument)?;
    let member_id = one.row.member_id;
    let what = json!({ "document_ids": [document_id], "member_id": member_id });
    let (action, member) = ("staff.document_view", member_id.to_string());
    looked(&state.pool, staff_id, action, &member, &what).await?;
    Ok(one)
}

/// The papers `which` names as staff see them, each value beside what we know.
async fn opened(state: &AppState, which: Which) -> anyhow::Result<Vec<StaffDocument>> {
    let vault = state.vault.as_ref();
    let only = match which {
        Which::Listing(listing_id) => Some(listing_id),
        Which::One(_) | Which::Member(_) => None,
    };
    let mut papers = Vec::new();
    for paper in store::open(&state.pool, vault, which).await? {
        let store::Opened {
            row,
            object_key,
            masking,
            values,
            history,
            read_again,
        } = paper;
        let mut fields = fields(row.kind, values, state.queries.certificate_confidence_floor);
        compare::compare(&state.pool, vault, &row, only, &mut fields).await?;
        let (pages, url_expires_at) = state
            .papers
            .links(row.member_id, &object_key, masking)
            .await?;
        let left = state.queries.read_again_per_paper - read_again;
        papers.push(StaffDocument {
            row,
            pages,
            url_expires_at,
            fields,
            history,
            reads_left_today: u8::try_from(left.max(0)).unwrap_or(u8::MAX),
        });
    }
    Ok(papers)
}

/// The fields a paper of `kind` shows, in the order staff see them.
const fn fields_of(kind: Kind) -> &'static [Field] {
    match kind {
        Kind::BusinessCertificate => &[
            Field::RegistrationNumber,
            Field::TradeName,
            Field::Representative,
            Field::OpenedOn,
            Field::Address,
            Field::Sector,
            Field::Item,
            Field::CorporateRegistrationNumber,
        ],
        Kind::TitleDeed => &[Field::Address, Field::Owner],
        Kind::PowerOfAttorney => &[
            Field::Principal,
            Field::Agent,
            Field::Address,
            Field::WrittenOn,
        ],
        Kind::SealCertificate => &[Field::Name, Field::IssuedOn, Field::ResidentNumberFront],
        Kind::Other => &[],
    }
}

/// A line for each value read, unsure below `floor`, and one for each field of `kind` that was not.
fn fields(kind: Kind, values: Values, floor: f32) -> Vec<FieldRead> {
    let order = fields_of(kind);
    let at = |field: Field| order.iter().position(|one| *one == field);
    let mut lines: Vec<FieldRead> = values
        .values
        .into_iter()
        .map(|value| FieldRead {
            field: value.field,
            read: true,
            unsure: value.is_unsure(floor),
            text: Some(value.text),
            confidence: value.confidence,
            region: value.region,
            compared: Vec::new(),
        })
        .collect();
    for field in order {
        if !lines.iter().any(|line| line.field == *field) {
            lines.push(FieldRead {
                field: *field,
                read: false,
                text: None,
                confidence: None,
                unsure: false,
                region: None,
                compared: Vec::new(),
            });
        }
    }
    // A corporation's number read beside a deed's owner has no line of its own when there is none: it comes last.
    lines.sort_by_key(|line| at(line.field).unwrap_or(order.len()));
    lines
}

/// 직원이 서류를 다시 읽게 한다. 보관된 그림을 읽고, 이미 정한 신청과 매물은 바뀌지 않는다.
#[utoipa::path(
    post,
    path = "/v1/staff/documents/{document_id}/reading",
    operation_id = "staffReadDocumentAgain",
    responses(
        (status = 202, description = "읽기를 기다린다.", body = StaffDocumentRow),
        (status = 404, description = "그런 서류가 없거나 지웠다."),
        (status = 409, description = "이미 기다리거나 읽는 중이다."),
        (status = 429, description = "오늘 더 읽을 수 없다(서류마다 3번, 전체 50번)."),
    )
)]
pub(crate) async fn staff_read_again(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Staff>,
    Path(document_id): Path<Uuid>,
) -> Answer<(StatusCode, Json<StaffDocumentRow>)> {
    let mut tx = state.pool.begin().await?;
    let asked = ask_again(&mut tx, &state, document_id, &caller.staff_id).await;
    store::let_go(tx, asked).await?;
    let row = store::row(&state.pool, &*state.vault, document_id)
        .await?
        .ok_or(Reason::NoSuchDocument)?;
    Ok((StatusCode::ACCEPTED, Json(row)))
}

/// Has the machine read `document_id` again for `staff_id`, in `tx`.
async fn ask_again(
    tx: &mut PgConnection,
    state: &AppState,
    document_id: Uuid,
    staff_id: &str,
) -> Answer<()> {
    if !store::hold(tx, document_id).await? {
        return Err(Reason::PaperBusy.into());
    }
    let member_id = store::member_of(tx, document_id)
        .await?
        .ok_or(Reason::NoSuchDocument)?;
    for (of, most) in [
        (Some(document_id), state.queries.read_again_per_paper),
        (None, state.queries.read_again_per_day),
    ] {
        if store::read_again(tx, of).await? >= most {
            return Err(Reason::TooManyReadings.into());
        }
    }
    if !store::ask_to_read(tx, document_id, Some(staff_id)).await? {
        return Err(Reason::BeingRead.into());
    }
    let (actor, what) = (
        format!("staff:{staff_id}"),
        json!({ "document_id": document_id }),
    );
    let object = member_id.to_string();
    audit(tx, "staff.document_read_again", &actor, &object, &what).await?;
    Ok(())
}

/// 직원이 주민등록번호 뒤 여섯 자리를 칠한다. 칠한 그림만 남고 앞의 그림은 지워진다.
#[utoipa::path(
    post,
    path = "/v1/staff/documents/{document_id}/mask",
    operation_id = "staffMaskDocument",
    request_body = MaskRegions,
    responses(
        (status = 200, description = "칠한 뒤의 서류.", body = StaffDocument),
        (status = 404, description = "그런 서류가 없거나 지금 칠할 수 없다."),
        (status = 409, description = "다른 직원이 칠하거나 기계가 읽는 중이다."),
        (status = 422, description = "자리가 쪽 밖이다."),
    )
)]
pub(crate) async fn staff_mask(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Staff>,
    Path(document_id): Path<Uuid>,
    Json(MaskRegions { regions }): Json<MaskRegions>,
) -> Answer<Json<StaffDocument>> {
    mask::paint(&state, document_id, &regions, &caller.staff_id).await?;
    Ok(Json(seen(&state, document_id, &caller.staff_id).await?))
}

/// 직원이 회원 하나의 서류들을 연다, 새것부터 100장.
#[utoipa::path(
    get,
    path = "/v1/staff/members/{member_id}/documents",
    operation_id = "staffMemberDocuments",
    responses(
        (status = 200, description = "서류들.", body = [StaffDocument]),
        (status = 404, description = "그런 회원이 없거나 탈퇴했다."),
    )
)]
pub(crate) async fn staff_of_member(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Staff>,
    Path(member_id): Path<Uuid>,
) -> Answer<Json<Vec<StaffDocument>>> {
    let mut reads = state.pool.acquire().await?;
    let is_member = is_member(&mut reads, member_id).await?;
    drop(reads);
    if !is_member {
        return Err(Reason::NoSuchMember.into());
    }
    let papers = opened(&state, Which::Member(member_id)).await?;
    let what = json!({ "document_ids": ids(&papers), "member_id": member_id });
    let (staff, action) = (&caller.staff_id, "staff.document_view");
    looked(&state.pool, staff, action, &member_id.to_string(), &what).await?;
    Ok(Json(papers))
}

fn ids<'a>(papers: impl IntoIterator<Item = &'a StaffDocument>) -> Vec<Uuid> {
    papers
        .into_iter()
        .map(|paper| paper.row.document_id)
        .collect()
}

/// 직원이 직거래 매물의 소유 확인 서류들을 연다, 새것부터 100장. 견준 것은 이 매물의 것만 싣는다. 여기서 등기부를 열어야 매물을 게시할 수 있다. 결정은 직원이 하고, 볼 때마다 감사한다.
#[utoipa::path(
    get,
    path = "/v1/staff/listings/{listing_id}/ownership",
    operation_id = "staffListingOwnership",
    responses((status = 200, description = "그 매물에 붙은 서류들.", body = [StaffDocument]))
)]
pub(crate) async fn staff_ownership(
    Extracted(state): Extracted<AppState>,
    caller: Caller<Staff>,
    Path(listing_id): Path<Uuid>,
) -> Answer<Json<Vec<StaffDocument>>> {
    let papers = opened(&state, Which::Listing(listing_id)).await?;
    // One with no page to show yet was not looked at.
    let shown = ids(papers.iter().filter(|paper| !paper.pages.is_empty()));
    let whose: BTreeSet<Uuid> = papers.iter().map(|paper| paper.row.member_id).collect();
    let mut tx = state.pool.begin().await?;
    store::looked(&mut tx, &shown, listing_id, &caller.staff_id).await?;
    audit(
        &mut tx,
        "staff.document_view",
        &format!("staff:{}", caller.staff_id),
        &listing_id.to_string(),
        &json!({ "listing_id": listing_id, "document_ids": ids(&papers), "member_ids": whose }),
    )
    .await?;
    tx.commit().await?;
    tell_of_many(&state.pool, &caller.staff_id).await;
    Ok(Json(papers))
}

/// 언제부터를 묻는지.
#[derive(Clone, Copy, Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Since {
    /// 심사하는 판이 쓰인 때.
    pub since: DateTime<Utc>,
}

/// 매물의 서류를 직원이 봤는지.
#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct OwnershipOpened {
    /// 참이면 직원이 `since` 뒤에 등기부를 열어 봤다.
    pub title_deed: bool,
    /// 참이면 주민등록번호를 아직 다 가리지 않은 서류가 있어 결정할 수 없다.
    pub unpainted: bool,
    /// 직원이 연 등기부들에서 읽은 소유자의 수. 토지와 건물의 등기부에 같은 이름이 있으면 한 사람이고, 한 등기부 안의 같은 이름은 두 사람이다. 소유자를 못 읽었거나 확실하지 않은 등기부가 있으면 null.
    pub owners: Option<usize>,
    /// 직원이 `since` 뒤에 연 위임장들.
    pub powers_of_attorney: Vec<Uuid>,
    /// 직원이 `since` 뒤에 연 인감증명서들.
    pub seal_certificates: Vec<Uuid>,
}

/// How many people own what `deeds` are of; none when one of them names no owner we read, or one that is to be checked
/// (doubtful, or read with less confidence than `floor`): another may be missing beside it.
fn owners(deeds: &[Values], floor: f32) -> Option<usize> {
    let mut most: BTreeMap<String, usize> = BTreeMap::new();
    for deed in deeds {
        let mut named: BTreeMap<String, usize> = BTreeMap::new();
        for owner in deed
            .values
            .iter()
            .filter(|value| value.field == Field::Owner)
        {
            if owner.is_unsure(floor) {
                return None;
            }
            *named.entry(compact(&owner.text)).or_default() += 1;
        }
        if named.is_empty() {
            return None;
        }
        for (name, times) in named {
            let known = most.entry(name).or_default();
            *known = times.max(*known);
        }
    }
    Some(most.values().sum())
}

/// 직원이 그 매물의 등기부를 열어 봤는지, 아직 가리지 않은 서류가 있는지. 매물 서비스가 심사를 결정할 때 묻는다.
#[utoipa::path(
    get,
    path = "/v1/listings/{listing_id}/ownership/opened",
    operation_id = "titleDeedOpened",
    params(Since),
    responses((status = 200, description = "본 것.", body = OwnershipOpened))
)]
pub(crate) async fn ownership_opened(
    Extracted(state): Extracted<AppState>,
    Path(listing_id): Path<Uuid>,
    Query(Since { since }): Query<Since>,
) -> Answer<Json<OwnershipOpened>> {
    let mut said = OwnershipOpened {
        unpainted: store::one_unpainted(&state.pool, listing_id).await?,
        ..OwnershipOpened::default()
    };
    let mut deeds = Vec::new();
    for (document_id, member_id, kind) in store::looked_at(&state.pool, listing_id, since).await? {
        match kind {
            Kind::TitleDeed => {
                let vault = state.vault.as_ref();
                deeds.push(store::values(&state.pool, vault, member_id, document_id).await?);
            }
            Kind::PowerOfAttorney => said.powers_of_attorney.push(document_id),
            Kind::SealCertificate => said.seal_certificates.push(document_id),
            Kind::BusinessCertificate | Kind::Other => {}
        }
    }
    said.title_deed = !deeds.is_empty();
    said.owners = owners(&deeds, state.queries.certificate_confidence_floor);
    Ok(Json(said))
}

#[cfg(test)]
mod tests {
    use super::{fields, owners, Field, Kind, Values};
    use crate::document::values::Value;

    #[test]
    fn an_owner_of_two_deeds_is_one_and_two_of_one_name_on_a_deed_are_two() {
        let deed = |names: &[&str]| Values {
            values: names
                .iter()
                .map(|name| Value {
                    field: Field::Owner,
                    text: (*name).to_owned(),
                    confidence: None,
                    doubtful: false,
                    region: None,
                })
                .collect(),
            ..Values::default()
        };
        let land = deed(&["합성 일", "합성이"]);
        assert_eq!(owners(&[land.clone(), deed(&["합성일"])], 90.0), Some(2));
        assert_eq!(
            owners(&[land.clone(), deed(&["합성일", "합성일"])], 90.0),
            Some(3)
        );
        assert_eq!(owners(&[land.clone(), deed(&[])], 90.0), None);
        let mut lacks_one = land.clone();
        lacks_one.values[0].doubtful = true;
        assert_eq!(owners(&[lacks_one], 90.0), None);
        let mut blurred = land;
        blurred.values[0].confidence = Some(80.0);
        assert_eq!(owners(&[blurred], 90.0), None);
    }

    #[test]
    fn staff_see_a_line_for_each_value_and_one_for_each_field_not_read() {
        let value = |field, text: &str| Value {
            field,
            text: text.to_owned(),
            confidence: Some(if text == "합성이" { 71.0 } else { 99.0 }),
            doubtful: false,
            region: None,
        };
        let read = Values {
            values: vec![
                value(Field::Owner, "합성일"),
                value(Field::CorporateRegistrationNumber, "9999999999999"),
                value(Field::Owner, "합성이"),
            ],
            ..Values::default()
        };
        let lines: Vec<_> = fields(Kind::TitleDeed, read, 90.0)
            .into_iter()
            .map(|line| (line.field, line.text, line.unsure))
            .collect();
        assert_eq!(
            lines,
            [
                (Field::Address, None, false),
                (Field::Owner, Some("합성일".to_owned()), false),
                (Field::Owner, Some("합성이".to_owned()), true),
                (
                    Field::CorporateRegistrationNumber,
                    Some("9999999999999".to_owned()),
                    false
                ),
            ]
        );
    }
}
