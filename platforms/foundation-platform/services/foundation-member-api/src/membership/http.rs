//! The routes of places: a member's own, an organization's people, invites, and staff's.

use axum::{extract::State, http::StatusCode};
use chrono::{DateTime, Utc};
use foundation_shared_kernel::{MemberId, OrganizationId};
use serde::{Deserialize, Serialize};
use serde_json::json;
use service_shell::{commit, Caller, Json, Member, Path, Problem, Query, Refused, Staff};
use sqlx::{FromRow, PgConnection};
use utoipa::{IntoParams, ToSchema};

use super::{
    roster::{at_office, RosterPerson},
    rules,
    store::{self, By, Change, NewPlace, Place},
    Duty, EndedReason, Role, VerifiedThrough,
};
use crate::{
    audit,
    claim::{attempt, file::digits, office::roster_role},
    identity,
    organization::{self, Kind, Organization, Standing},
    refusal::Reason,
    staff::{evidence, is_member, names},
    standing,
    suspension::{self, Suspension},
    Answer, AppState,
};

/// 나의 소속 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Membership {
    /// 나의 회원 id. 소속의 주소 `/v1/organizations/{organization_id}/members/{member_id}` 의 뒷자리다.
    #[schema(value_type = uuid::Uuid)]
    pub member_id: MemberId,
    /// 조직.
    pub organization: Organization,
    /// 역할.
    pub role: Role,
    /// 거기서 내가 할 수 있는 일.
    pub can: Vec<Duty>,
    /// 들어온 때.
    pub joined_at: DateTime<Utc>,
}

/// 대표가 사람에게 줄 수 있는 역할 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct RoleToGive {
    /// 역할.
    pub role: Role,
    /// 그 역할이 할 수 있는 일.
    pub can: Vec<Duty>,
}

/// 대표가 보는, 함께하는 사람 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct OrganizationMember {
    /// 회원 id.
    #[schema(value_type = uuid::Uuid)]
    pub member_id: MemberId,
    /// 역할.
    pub role: Role,
    /// 대표가 이 사람에게 줄 수 있는 역할들, 지금 역할도 있다. 대표의 역할은 바꾸지 못해 빈 배열이다.
    pub may_be: Vec<RoleToGive>,
    /// 들어온 때.
    pub joined_at: DateTime<Utc>,
    /// 본인인증한 이름. 없으면 null 이고 `contact_hint` 로 알아본다.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 가린 이메일. 이메일이 없으면 null.
    #[schema(required = true)]
    pub contact_hint: Option<String>,
    /// 중개사 명부가 지금 적은 그 사람. 명부의 이 사무소에 없으면 null 이고, 오르면 하루 안에 나온다.
    #[schema(required = true)]
    pub roster: Option<RosterPerson>,
}

/// 같은 조직에 있는 사람 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Colleague {
    /// 회원 id.
    #[schema(value_type = uuid::Uuid)]
    pub member_id: MemberId,
    /// 본인인증한 이름. 없으면 null.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 역할.
    pub role: Role,
    /// 거기서 이 사람이 할 수 있는 일. 매물은 `take_charge` 가 있는 사람만 넘겨받는다.
    pub can: Vec<Duty>,
}

/// 역할 바꾸기.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RoleChange {
    /// 새 역할. 대표는 줄 수 없다.
    pub role: Role,
}

/// 사무소의 지금 초대 코드. 받은 회원은 바로 들어온다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Invite {
    /// 코드 8자.
    pub code: String,
    /// 만든 때.
    pub made_at: DateTime<Utc>,
    /// 끝나는 때.
    pub expires_at: DateTime<Utc>,
}

/// 초대 코드가 부르는 사무소.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct InvitedTo {
    /// 조직 id.
    #[schema(value_type = uuid::Uuid)]
    pub organization_id: OrganizationId,
    /// 상호. 명부에 아직 없으면 null.
    #[schema(required = true)]
    pub name: Option<String>,
}

/// 매물 서비스가 묻는 소속 하나: 이 회원이 이 조직으로 지금 매물을 올릴 수 있는지.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ListingMembership {
    /// 조직 id.
    #[schema(value_type = uuid::Uuid)]
    pub organization_id: OrganizationId,
    /// 갈래.
    pub kind: Kind,
    /// 회원 id.
    #[schema(value_type = uuid::Uuid)]
    pub member_id: MemberId,
    /// 역할.
    pub role: Role,
    /// 영업 상태. `open` 일 때만 새 매물을 올린다.
    pub standing: Standing,
    /// 대표 회원들, 먼저 들어온 사람부터. 중개보조원이 올린 매물의 담당은 첫 사람이다.
    #[schema(value_type = Vec<uuid::Uuid>)]
    pub representative_member_ids: Vec<MemberId>,
}

/// 직원이 보는 회원 하나와 그 소속들.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StaffMemberships {
    /// 회원의 이름. 회원 정보에 이름이 없으면 null.
    #[schema(required = true)]
    pub member_name: Option<String>,
    /// 지금의 정지. 정지되지 않았으면 null.
    #[schema(required = true)]
    pub suspension: Option<Suspension>,
    /// 소속들. 지금 것 먼저, 끝난 것도.
    pub memberships: Vec<StaffMembership>,
}

/// 직원이 보는 회원의 소속 하나. 끝난 것도 나온다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StaffMembership {
    /// 조직.
    pub organization: Organization,
    /// 역할.
    pub role: Role,
    /// 지금 소속인지.
    pub active: bool,
    /// 무엇으로 확인하고 들어왔나.
    pub verified_through: VerifiedThrough,
    /// 들어온 때.
    pub joined_at: DateTime<Utc>,
    /// 끝난 때. 지금 소속이면 null.
    #[schema(required = true)]
    pub ended_at: Option<DateTime<Utc>>,
    /// 끝난 까닭. 지금 소속이면 null.
    #[schema(required = true)]
    pub ended_reason: Option<EndedReason>,
}

impl From<Place> for Membership {
    fn from(place: Place) -> Self {
        Self {
            member_id: place.member_id,
            can: place.can,
            organization: place.organization,
            role: place.role,
            joined_at: place.joined_at,
        }
    }
}

impl From<Place> for StaffMembership {
    fn from(place: Place) -> Self {
        Self {
            organization: place.organization,
            role: place.role,
            active: place.active,
            verified_through: place.verified_through,
            joined_at: place.joined_at,
            ended_at: place.ended_at,
            ended_reason: place.ended_reason,
        }
    }
}

/// 직원이 서류를 확인하고 회원을 조직에 넣는다. 끝난 소속을 되돌리는 길이기도 하다.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StaffPlacement {
    /// 조직의 갈래.
    pub kind: Kind,
    /// 중개사무소의 시군구 코드(5자리). 사업자면 뺀다.
    #[schema(pattern = "^[0-9]{5}$")]
    pub sigungu_code: Option<String>,
    /// 중개사무소 등록번호 또는 사업자등록번호 10자리.
    #[schema(min_length = 1, max_length = 64)]
    pub registration_number: String,
    /// 역할. 사업자는 `representative` 만.
    pub role: Role,
    /// 확인한 서류와 방법. 개인정보는 적지 않는다.
    #[schema(min_length = 1, max_length = 2000)]
    pub note: String,
}

/// 명부에서 찾은 중개사무소. 소속에 넣을 때 이 시군구 코드와 등록번호를 보낸다.
#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct RosterBrokerOffice {
    /// 시군구 코드(5자리).
    pub sigungu_code: String,
    /// 명부에 적힌 그대로의 등록번호.
    pub registration_number: String,
    /// 상호. 명부에 없으면 null.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 명부에 적힌 도로명 주소, 없으면 지번 주소. 둘 다 없으면 null.
    #[schema(required = true)]
    pub address: Option<String>,
    /// 명부에 적힌 영업 상태(영업중, 휴업 등). 명부에 없으면 null.
    #[schema(required = true)]
    pub status_name: Option<String>,
}

/// `GET /v1/staff/broker-offices` query.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BrokerOfficesQuery {
    /// 등록번호. 띄어쓰기와 - 는 따지지 않는다.
    #[param(min_length = 1, max_length = 64)]
    registration_number: String,
}

/// 직원이 회원의 소속을 끝낸다.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StaffEnding {
    /// 까닭. 개인정보는 적지 않는다.
    #[schema(min_length = 1, max_length = 2000)]
    pub note: String,
}

/// 부른 회원의 지금 소속들.
#[utoipa::path(
    get,
    path = "/v1/me/memberships",
    operation_id = "myMemberships",
    responses((status = 200, description = "지금의 소속.", body = [Membership]))
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<Member>,
) -> Answer<Json<Vec<Membership>>> {
    let mut reads = state.pool.acquire().await?;
    let member_id = caller.member_id;
    let places = store::of_member(&mut reads, member_id, None, false).await?;
    Ok(Json(places.into_iter().map(Membership::from).collect()))
}

/// `member_id` must have `duty` in `organization_id` now.
async fn must(
    reads: &mut PgConnection,
    organization_id: OrganizationId,
    member_id: MemberId,
    duty: Duty,
) -> Answer<()> {
    match store::duties(reads, organization_id, member_id).await? {
        Some(can) if can.contains(&duty) => Ok(()),
        _ => Err(Reason::NotRepresentative.into()),
    }
}

/// An email as its organization's representative may see it: its first letters and its top-level domain.
fn email_hint(email: &str) -> Option<String> {
    let (local, domain) = email.trim().split_once('@')?;
    let first = |text: &str| text.chars().next();
    let tld = domain.rsplit_once('.').map(|(_, tld)| tld)?;
    Some(format!("{}***@{}***.{tld}", first(local)?, first(domain)?))
}

/// Those of the organization's `roles` that a member of role `from` may be given.
fn roles_to_give(roles: &[(Role, Vec<Duty>)], from: Role) -> Vec<RoleToGive> {
    roles
        .iter()
        .filter(|(to, _)| rules::may_set_role(from, *to))
        .map(|(role, can)| RoleToGive {
            role: *role,
            can: can.clone(),
        })
        .collect()
}

/// The people of `organization_id`, or `whose` alone, for its representative `member_id`: opening their names and
/// emails is one audited read.
async fn shown(
    state: &AppState,
    member_id: MemberId,
    organization_id: OrganizationId,
    whose: Option<MemberId>,
) -> Answer<Vec<OrganizationMember>> {
    let mut reads = state.pool.acquire().await?;
    must(&mut reads, organization_id, member_id, Duty::Oversee).await?;
    let people = store::people(&mut reads, organization_id, whose).await?;
    let roles = store::roles(&mut reads, organization_id).await?;
    // Each value is opened with its member's key, a call each: no connection waits with them.
    drop(reads);
    let mut shown = Vec::with_capacity(people.len());
    for person in people {
        let (of, vault) = ((person.member_id, person.contact_id), state.vault.as_ref());
        let open = |column: &'static str, sealed: Option<Vec<u8>>| async move {
            match sealed {
                Some(sealed) => vault
                    .open(of.0, column, of.1.as_uuid(), &sealed)
                    .await
                    .map(Some),
                None => Ok(None),
            }
        };
        let name = open("name", person.name).await?;
        let contact_hint = open("email", person.email).await?;
        let roster = person
            .listed
            .then(|| RosterPerson::new(person.member_kind_name, person.position_name.as_deref()));
        shown.push(OrganizationMember {
            member_id: person.member_id,
            role: person.role,
            may_be: roles_to_give(&roles, person.role),
            joined_at: person.joined_at,
            name,
            contact_hint: contact_hint.as_deref().and_then(email_hint),
            roster,
        });
    }
    let ids: Vec<MemberId> = shown.iter().map(|person| person.member_id).collect();
    let mut tx = state.pool.begin().await?;
    audit(
        &mut tx,
        "organization.members_read",
        &format!("member:{member_id}"),
        &organization_id.to_string(),
        &json!({ "attributes": ["name", "contact_hint"], "member_ids": ids }),
    )
    .await?;
    commit(tx).await?;
    Ok(shown)
}

/// 대표가 함께하는 사람들을 본다(대표 먼저, 그다음 들어온 순). 감사 기록 하나를 남긴다.
#[utoipa::path(
    get,
    path = "/v1/organizations/{organization_id}/members",
    operation_id = "organizationMembers",
    params(("organization_id" = Uuid, Path)),
    responses(
        (status = 200, description = "지금 함께하는 사람.", body = [OrganizationMember]),
        (status = 403, description = "이 조직의 대표가 아니다."),
    )
)]
pub(crate) async fn people(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<OrganizationId>,
) -> Answer<Json<Vec<OrganizationMember>>> {
    Ok(Json(
        shown(&state, caller.member_id, organization_id, None).await?,
    ))
}

/// 그 조직의 사람이면 누구나 함께하는 사람의 이름과 역할을 본다(대표 먼저, 그다음 들어온 순).
///
/// 감사 기록은 남기지 않는다.
#[utoipa::path(
    get,
    path = "/v1/organizations/{organization_id}/colleagues",
    operation_id = "colleagues",
    params(("organization_id" = Uuid, Path)),
    responses(
        (status = 200, description = "지금 함께하는 사람.", body = [Colleague]),
        (status = 403, description = "이 조직의 사람이 아니다."),
    )
)]
pub(crate) async fn colleagues(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<OrganizationId>,
) -> Answer<Json<Vec<Colleague>>> {
    let mut reads = state.pool.acquire().await?;
    if store::duties(&mut reads, organization_id, caller.member_id)
        .await?
        .is_none()
    {
        return Err(Reason::NotRepresentative.into());
    }
    let people = store::people(&mut reads, organization_id, None).await?;
    drop(reads);
    // As their representative sees them: only a name their verification gave.
    let verified = people.iter().filter(|person| person.name.is_some());
    let verified = verified.map(|person| person.member_id).collect();
    let mut names = names(&state.pool, state.vault.as_ref(), verified).await?;
    let colleague = |person: store::Person| Colleague {
        member_id: person.member_id,
        name: names.remove(&person.member_id),
        role: person.role,
        can: person.can,
    };
    Ok(Json(people.into_iter().map(colleague).collect()))
}

/// Holds two members still, always in one order.
async fn hold_both(tx: &mut PgConnection, one: MemberId, other: MemberId) -> sqlx::Result<()> {
    store::hold(tx, one.min(other)).await?;
    store::hold(tx, one.max(other)).await
}

/// 대표가 역할을 정한다. 명부와 달라도 막지 않는다.
#[utoipa::path(
    patch,
    path = "/v1/organizations/{organization_id}/members/{member_id}",
    operation_id = "setMemberRole",
    params(("organization_id" = Uuid, Path), ("member_id" = Uuid, Path)),
    request_body = RoleChange,
    responses(
        (status = 200, description = "바꾼 뒤의 그 사람.", body = OrganizationMember),
        (status = 403, description = "이 조직의 대표가 아니다."),
        (status = 404, description = "지금 그 회원이 없거나 대표다."),
        (status = 422, description = "줄 수 없는 역할이다."),
    )
)]
pub(crate) async fn set_role(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path((organization_id, member_id)): Path<(OrganizationId, MemberId)>,
    Json(change): Json<RoleChange>,
) -> Answer<Json<OrganizationMember>> {
    let me = caller.member_id;
    let mut tx = state.pool.begin().await?;
    hold_both(&mut tx, me, member_id).await?;
    must(&mut tx, organization_id, me, Duty::ManagePeople).await?;
    let from = store::role(&mut tx, organization_id, member_id)
        .await?
        .filter(|role| *role != Role::Representative)
        .ok_or(Reason::NoSuchMembership)?;
    if !rules::may_set_role(from, change.role) {
        return Err(Reason::RoleNotGiven.into());
    }
    let to = Change::Role(change.role);
    store::change(&mut tx, organization_id, member_id, to, By::Member(me)).await?;
    commit(tx).await?;
    let person = shown(&state, me, organization_id, Some(member_id)).await?;
    Ok(Json(
        person.into_iter().next().ok_or(Reason::NoSuchMembership)?,
    ))
}

/// 대표가 내보내거나, 회원이 스스로 나간다(`member_id` 가 나일 때, 대표도 된다). 마지막 사람이 나가면 조직의 매물이 보이지 않는다.
#[utoipa::path(
    delete,
    path = "/v1/organizations/{organization_id}/members/{member_id}",
    operation_id = "endMembership",
    params(("organization_id" = Uuid, Path), ("member_id" = Uuid, Path)),
    responses(
        (status = 204, description = "끝냈다."),
        (status = 403, description = "이 조직의 대표가 아니고 나의 소속도 아니다."),
        (status = 404, description = "지금 그 회원이 없거나, 나 아닌 대표다."),
    )
)]
pub(crate) async fn end(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path((organization_id, member_id)): Path<(OrganizationId, MemberId)>,
) -> Answer<StatusCode> {
    let me = caller.member_id;
    let themself = me == member_id;
    let mut tx = state.pool.begin().await?;
    hold_both(&mut tx, me, member_id).await?;
    if !themself {
        must(&mut tx, organization_id, me, Duty::ManagePeople).await?;
    }
    let reason = if themself {
        EndedReason::Resigned
    } else {
        EndedReason::Removed
    };
    store::role(&mut tx, organization_id, member_id)
        .await?
        .filter(|whose| rules::may_end(*whose, themself))
        .ok_or(Reason::NoSuchMembership)?;
    let end = Change::End(reason);
    store::change(&mut tx, organization_id, member_id, end, By::Member(me)).await?;
    commit(tx).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The current invite code of `organization_id` for its representative, a new one when `remake`.
async fn code(
    state: &AppState,
    member_id: MemberId,
    organization_id: OrganizationId,
    remake: bool,
) -> Answer<Json<Invite>> {
    let mut tx = state.pool.begin().await?;
    must(&mut tx, organization_id, member_id, Duty::ManagePeople).await?;
    let invite = state
        .queries
        .invite(&mut tx, organization_id, member_id, remake)
        .await?;
    commit(tx).await?;
    Ok(Json(invite))
}

/// 대표가 지금 초대 코드를 본다. 없거나 기한이 지났으면 새로 만든다.
#[utoipa::path(
    get,
    path = "/v1/organizations/{organization_id}/invite",
    operation_id = "invite",
    params(("organization_id" = Uuid, Path)),
    responses(
        (status = 200, description = "지금 초대 코드.", body = Invite),
        (status = 403, description = "이 중개사무소의 대표가 아니다."),
    )
)]
pub(crate) async fn invite(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<OrganizationId>,
) -> Answer<Json<Invite>> {
    code(&state, caller.member_id, organization_id, false).await
}

/// 대표가 초대 코드를 다시 만든다. 옛 코드는 바로 끝난다.
#[utoipa::path(
    post,
    path = "/v1/organizations/{organization_id}/invite",
    operation_id = "remakeInvite",
    params(("organization_id" = Uuid, Path)),
    responses(
        (status = 200, description = "새 초대 코드.", body = Invite),
        (status = 403, description = "이 중개사무소의 대표가 아니다."),
    )
)]
pub(crate) async fn remake_invite(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<OrganizationId>,
) -> Answer<Json<Invite>> {
    code(&state, caller.member_id, organization_id, true).await
}

/// Refuses a join for `reason`, counted against `member_id`'s day.
async fn refused<T>(state: &AppState, member_id: MemberId, reason: Reason) -> Answer<T> {
    let problem = Problem::from(reason);
    let mut tx = state.pool.begin().await?;
    attempt::count(&mut tx, member_id, Refused::code(&reason)).await?;
    commit(tx).await?;
    Err(problem)
}

/// 초대 코드가 부르는 사무소. 들어가기 전에 확인한다. 없는 코드는 하루 실패 수에 센다.
#[utoipa::path(
    get,
    path = "/v1/invites/{code}",
    operation_id = "invitedTo",
    params(("code" = String, Path, description = "초대 코드(8자, 대소문자·띄어쓰기·- 는 따지지 않는다).", min_length = 1, max_length = 32)),
    responses(
        (status = 200, description = "코드가 부르는 사무소.", body = InvitedTo),
        (status = 422, description = "code: unknown_invite 지금 어느 사무소의 코드도 아니다."),
        (status = 429, description = "지난 하루 거절이 너무 많다."),
    )
)]
pub(crate) async fn invited_to(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(typed): Path<String>,
) -> Answer<Json<InvitedTo>> {
    let _answering = state
        .queries
        .may_claim(&state.pool, caller.member_id)
        .await??;
    let mut reads = state.pool.acquire().await?;
    let office = state.queries.invited_to(&mut reads, &typed).await?;
    drop(reads);
    match office {
        Some(office) => Ok(Json(InvitedTo {
            organization_id: office.organization_id,
            name: office.name,
        })),
        None => refused(&state, caller.member_id, Reason::UnknownInvite).await,
    }
}

/// 초대 코드로 들어온다. 본인인증한 이름이 명부에 있으면 명부의 직위로, 없으면 중개보조원으로 시작한다. 이미 소속이면 그대로 답한다.
#[utoipa::path(
    post,
    path = "/v1/invites/{code}/join",
    operation_id = "join",
    params(("code" = String, Path, description = "초대 코드.", min_length = 1, max_length = 32)),
    responses(
        (status = 200, description = "지금의 소속.", body = Membership),
        (status = 403, description = "code: not_verified 본인인증한 이름이 없다. 본인인증을 하고 다시 한다."),
        (status = 409, description = "code: organization_not_open 사무소가 영업 중이 아님, in_other_kind 사업자에 소속이 있음. 하루 실패 수에 센다."),
        (status = 422, description = "code: unknown_invite 어느 사무소의 코드도 아니다. 하루 실패 수에 센다."),
        (status = 429, description = "지난 하루 거절이 너무 많다."),
    )
)]
pub(crate) async fn join(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(typed): Path<String>,
) -> Answer<Json<Membership>> {
    let member_id = caller.member_id;
    let _answering = state.queries.may_claim(&state.pool, member_id).await??;
    let mut reads = state.pool.acquire().await?;
    let office = state.queries.invited_to(&mut reads, &typed).await?;
    drop(reads);
    let Some(office) = office else {
        return refused(&state, member_id, Reason::UnknownInvite).await;
    };
    let name = identity::verified_name(&state.pool, state.vault.as_ref(), member_id).await?;
    let (number, sigungu_code) = (&office.registration_number, office.sigungu_code.as_deref());
    let found = match name {
        Some(name) => at_office(&state.broker, &name, number, sigungu_code)
            .await
            .map_err(Problem::unavailable)?,
        // The owner's temporary member has no name to look for.
        None if identity::temporary(&state.pool, member_id).await? => None,
        None => return Err(Reason::NotVerified.into()),
    };
    // The roster's word is the role a member starts with, never more than a 소속 공인중개사: the representative decides it.
    let role = match found.as_ref().map(roster_role) {
        None | Some(Role::Assistant) => Role::Assistant,
        Some(Role::Broker | Role::Representative) => Role::Broker,
    };
    let organization_id = office.organization_id;
    let place = NewPlace {
        organization_id,
        member_id,
        role,
        verified_through: VerifiedThrough::Invite,
        roster_person_id: found.and_then(|found| found.roster_member_id),
        claim_id: None,
        by: By::Member(member_id),
    };
    let mut tx = state.pool.begin().await?;
    if let Err(refusal) = store::join(&mut tx, &place).await? {
        tx.rollback().await?;
        return refused(&state, member_id, refusal.into()).await;
    }
    let place = one(&mut tx, member_id, organization_id).await?;
    commit(tx).await?;
    Ok(Json(place.into()))
}

/// The place `member_id` has in `organization_id` now.
async fn one(
    reads: &mut PgConnection,
    member_id: MemberId,
    organization_id: OrganizationId,
) -> Answer<Place> {
    let places = store::of_member(reads, member_id, Some(organization_id), false).await?;
    Ok(places.into_iter().next().ok_or(Reason::NoSuchMembership)?)
}

/// 회원이 지금 이 조직에 속해 있는지와 조직의 영업 상태. 사업자는 국세청에 그 자리에서 묻고, 답이 없으면 마지막 답을 쓴다.
#[utoipa::path(
    get,
    path = "/v1/members/{member_id}/memberships/{organization_id}",
    operation_id = "listingMembership",
    params(("member_id" = Uuid, Path), ("organization_id" = Uuid, Path)),
    responses(
        (status = 200, description = "지금의 소속.", body = ListingMembership),
        (status = 404, description = "그 회원은 그 조직에 없다."),
    )
)]
pub(crate) async fn for_listing(
    State(state): State<AppState>,
    Path((member_id, organization_id)): Path<(MemberId, OrganizationId)>,
) -> Answer<Json<ListingMembership>> {
    let mut reads = state.pool.acquire().await?;
    let place = one(&mut reads, member_id, organization_id).await?;
    let representative_member_ids = store::representatives(&mut reads, organization_id).await?;
    drop(reads);
    let Organization {
        kind,
        standing,
        workplaces,
        ..
    } = place.organization;
    let now = match kind {
        Kind::Brokerage => None,
        Kind::Business => standing::ask_now(&state, organization_id, &workplaces).await?,
    };
    Ok(Json(ListingMembership {
        organization_id,
        kind,
        member_id,
        role: place.role,
        standing: now.unwrap_or(standing),
        representative_member_ids,
    }))
}

/// 직원이 회원의 소속들을 본다(지금 것 먼저, 끝난 것도).
#[utoipa::path(
    get,
    path = "/v1/staff/members/{member_id}/memberships",
    operation_id = "staffMemberships",
    params(("member_id" = Uuid, Path)),
    responses(
        (status = 200, description = "소속들.", body = StaffMemberships),
        (status = 404, description = "그런 회원이 없거나 탈퇴했다."),
    )
)]
pub(crate) async fn staff_list(
    State(state): State<AppState>,
    _: Caller<Staff>,
    Path(member_id): Path<MemberId>,
) -> Answer<Json<StaffMemberships>> {
    let mut reads = state.pool.acquire().await?;
    if !is_member(&mut reads, member_id).await? {
        return Err(Reason::NoSuchMember.into());
    }
    let places = store::of_member(&mut reads, member_id, None, true).await?;
    let suspension = suspension::now(&mut reads, member_id).await?;
    drop(reads);
    let vault = state.vault.as_ref();
    let mut names = names(&state.pool, vault, [member_id].into()).await?;
    Ok(Json(StaffMemberships {
        member_name: names.remove(&member_id),
        suspension,
        memberships: places.into_iter().map(Into::into).collect(),
    }))
}

/// 직원이 등록번호로 중개사무소를 찾는다. 같은 번호를 쓰는 시군구가 여럿이면 모두, 명부에 없으면 빈 목록.
#[utoipa::path(
    get,
    path = "/v1/staff/broker-offices",
    operation_id = "staffBrokerOffices",
    params(BrokerOfficesQuery),
    responses((status = 200, description = "명부의 지금 줄에서 그 번호를 가진 사무소들.", body = [RosterBrokerOffice]))
)]
pub(crate) async fn staff_broker_offices(
    State(state): State<AppState>,
    _caller: Caller<Staff>,
    Query(query): Query<BrokerOfficesQuery>,
) -> Answer<Json<Vec<RosterBrokerOffice>>> {
    let offices = sqlx::query_as(
        "SELECT sigungu_code, registration_no AS registration_number, office_name AS name, \
             COALESCE(road_address, jibun_address) AS address, status_name \
         FROM member.real_estate_broker_office \
         WHERE retired_by_load_id IS NULL \
           AND registration_key = regexp_replace($1, '[[:space:]-]', '', 'g') \
         ORDER BY sigungu_code, registration_no",
    )
    .bind(&query.registration_number)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(offices))
}

/// 직원이 회원을 조직에 넣는다. 조직이 없으면 만들고, 이미 그렇게 서 있으면 그대로 답한다. 끝난 소속도 이것으로 되돌린다.
#[utoipa::path(
    post,
    path = "/v1/staff/members/{member_id}/memberships",
    operation_id = "staffPlace",
    params(("member_id" = Uuid, Path)),
    request_body = StaffPlacement,
    responses(
        (status = 200, description = "지금의 소속.", body = StaffMembership),
        (status = 404, description = "그런 회원이 없거나 탈퇴했다."),
        (status = 409, description = "code: in_other_kind 다른 갈래의 조직에 소속이 있음, organization_not_open 폐업한 조직, member_suspended 이용이 정지된 회원."),
        (status = 422, description = "번호·역할·메모가 맞지 않다."),
    )
)]
pub(crate) async fn staff_place(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(member_id): Path<MemberId>,
    Json(placement): Json<StaffPlacement>,
) -> Answer<Json<StaffMembership>> {
    let note = evidence(&placement.note).ok_or(Reason::EvidenceInvalid)?;
    let (kind, number) = (placement.kind, placement.registration_number.trim());
    let sigungu_code = placement.sigungu_code.as_deref().map(str::trim);
    // An office by its 시군구 and number, a business by the number of any workplace of it.
    let office = match (kind, sigungu_code) {
        (Kind::Brokerage, Some(code))
            if digits(code, 5) && (1..=64).contains(&number.chars().count()) =>
        {
            Some(code)
        }
        (Kind::Business, None) if digits(number, 10) => None,
        _ => return Err(Reason::PlacementInvalid.into()),
    };
    if !rules::has_role(kind, placement.role) {
        return Err(Reason::PlacementInvalid.into());
    }
    let mut tx = state.pool.begin().await?;
    if !is_member(&mut tx, member_id).await? {
        return Err(Reason::NoSuchMember.into());
    }
    let organization_id = if let Some(code) = office {
        organization::store::office(&mut tx, code, number).await?
    } else {
        store::hold_business(&mut tx, number).await?;
        organization::store::business(&mut tx, number).await?
    };
    let place = NewPlace {
        organization_id,
        member_id,
        role: placement.role,
        verified_through: VerifiedThrough::Staff,
        roster_person_id: None,
        claim_id: None,
        by: By::Staff {
            id: &caller.staff_id,
            note,
        },
    };
    store::join(&mut tx, &place).await?.map_err(Reason::from)?;
    let place = one(&mut tx, member_id, organization_id).await?;
    commit(tx).await?;
    Ok(Json(place.into()))
}

/// 직원이 회원의 소속을 끝낸다.
#[utoipa::path(
    post,
    path = "/v1/staff/members/{member_id}/memberships/{organization_id}/end",
    operation_id = "staffEndMembership",
    params(("member_id" = Uuid, Path), ("organization_id" = Uuid, Path)),
    request_body = StaffEnding,
    responses(
        (status = 204, description = "끝냈다."),
        (status = 404, description = "지금 그 소속이 없다."),
        (status = 422, description = "메모가 비었거나 너무 길다."),
    )
)]
pub(crate) async fn staff_end(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path((member_id, organization_id)): Path<(MemberId, OrganizationId)>,
    Json(ending): Json<StaffEnding>,
) -> Answer<StatusCode> {
    let note = evidence(&ending.note).ok_or(Reason::EvidenceInvalid)?;
    let by = By::Staff {
        id: &caller.staff_id,
        note,
    };
    let end = Change::End(EndedReason::Removed);
    let mut tx = state.pool.begin().await?;
    if !store::change(&mut tx, organization_id, member_id, end, by).await? {
        return Err(Reason::NoSuchMembership.into());
    }
    commit(tx).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::email_hint;

    #[test]
    fn a_representative_sees_an_emails_first_letters_alone() {
        assert_eq!(
            email_hint("someone@mail.invalid").as_deref(),
            Some("s***@m***.invalid")
        );
        assert_eq!(email_hint("no address"), None);
    }
}
