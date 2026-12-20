//! A member's place in a broker office. The office's 대표 claims it: their identity verification's name must be the
//! name the roster lists as the 대표 of the office the registration number names. A 소속공인중개사 or 중개보조원 the
//! roster lists there asks to join, and the office's representative approves or refuses. The name is compared, never
//! kept; a member whose claims keep being refused is stopped for the day (`x-member.claims`).

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use catalog_domain::real_estate_broker::{BrokerMatch, BrokerVerifyQuery};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::identity::{IdentityError, IdentityVerifier};
use crate::inbox::{list, no_member, unavailable, unsigned};
use crate::vault::Vault;
use crate::{answer, audit, body, subject, uuid_parameter, AppState, Queries};

/// The body of an office claim (`BrokerageClaim` of the contract). No `Debug`: the token names a person.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerageClaim {
    /// The office's 등록번호.
    pub registration_no: String,
    /// The identity verification's result token.
    pub identity_token: String,
}

/// The body of a representative's decision (`BrokerageDecision` of the contract).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerageDecision {
    /// Approve the request, or refuse it.
    pub approve: bool,
}

/// Why a claim was refused, counted against the member's day.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The registration number is not one the roster could hold.
    Invalid,
    /// The verification agency refused the token.
    IdentityRefused,
    /// The verification names another person than the member's own.
    IdentityMismatch,
    /// The roster lists no one by that name in that office: the sources that answered.
    NoMatch(Vec<&'static str>),
    /// The roster does not hold the office 영업중 (휴업, 업무정지 … or no office row).
    OfficeNotOpen,
    /// The roster lists the person as a 중개보조원.
    Assistant,
}

impl Refusal {
    /// The refusal's name, what an answer and a log may say.
    #[must_use]
    pub const fn outcome(&self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::IdentityRefused => "identity_refused",
            Self::IdentityMismatch => "identity_mismatch",
            Self::NoMatch(_) => "no_match",
            Self::OfficeNotOpen => "office_not_open",
            Self::Assistant => "assistant",
        }
    }
}

/// What an office claim came to.
#[derive(Debug)]
pub enum Claim {
    /// The office's representative holds the place: the membership as it now stands.
    Joined(Value),
    /// Another member of the office waits for the representative: the request.
    Requested(Value),
    /// The sign-in has no member, or they left.
    NotAMember,
    /// The member has no identity verification on record to compare with.
    NotVerified,
    /// The member's claims were refused too often in the last day.
    TooManyFailures,
    /// The verification agency or the roster could not answer.
    Unavailable,
    /// Refused, and counted.
    Refused(Refusal),
    /// Found only by the live register, which does not give the office's 시군구.
    OfficeNotInRoster,
}

impl Claim {
    /// The outcome's name, what a log may say of a claim.
    #[must_use]
    pub const fn outcome(&self) -> &'static str {
        match self {
            Self::Joined(_) => "joined",
            Self::Requested(_) => "requested",
            Self::NotAMember => "not_a_member",
            Self::NotVerified => "not_verified",
            Self::TooManyFailures => "too_many_failures",
            Self::Unavailable => "unavailable",
            Self::Refused(refusal) => refusal.outcome(),
            Self::OfficeNotInRoster => "office_not_in_roster",
        }
    }
}

/// What a representative's decision came to.
#[derive(Debug)]
pub enum Decision {
    /// The member now holds the place: the membership.
    Approved(Value),
    /// The request is refused.
    Refused,
    /// The caller is not the office's representative.
    NotRepresentative,
    /// No request of that member waits in that office.
    NoRequest,
}

/// A member's role in an office, from the roster row that found them: an office's 대표 represents it,
/// a 중개보조원 assists, and every other registered person (공인중개사, 중개인) is a broker.
pub fn role(found: &BrokerMatch) -> &'static str {
    if found.position_name.as_deref() == Some("대표") {
        "representative"
    } else if found.member_kind_name.as_deref() == Some("중개보조원") {
        "assistant"
    } else {
        "broker"
    }
}

/// Why the roster row that found a member does not let them hold its office, if it does not. A 중개보조원 is never
/// let in: one who is not a 개업공인중개사 may not advertise property (공인중개사법 제18조의2), and holding an office
/// is what lets a member list its property.
pub fn ineligible(found: &BrokerMatch) -> Option<Refusal> {
    if found.office_status_name.as_deref() != Some("영업중") {
        Some(Refusal::OfficeNotOpen)
    } else if role(found) == "assistant" {
        Some(Refusal::Assistant)
    } else {
        None
    }
}

/// A request of the current version `alias` of `member.brokerage_membership_current`, in the contract's shape.
fn request_object(alias: &str) -> String {
    format!(
        "jsonb_build_object('brokerage_id', {alias}.brokerage_id, 'member_id', {alias}.member_id, \
         'role', {alias}.role, 'requested_at', {alias}.recorded_at)"
    )
}

/// `hong@mail.example.invalid` as `h***@m***.invalid`: enough for a representative to know a colleague, not to write to them.
fn email_hint(email: &str) -> Option<String> {
    let (local, domain) = email.trim().split_once('@')?;
    let first = |text: &str| text.chars().next();
    let tld = domain.rsplit_once('.').map(|(_, tld)| tld)?;
    Some(format!("{}***@{}***.{tld}", first(local)?, first(domain)?))
}

/// The current version of `member_id`'s place in `brokerage_id`: version, role, active, pending, and the proof.
type Current = (i32, String, bool, bool, Option<String>, Option<i64>);

async fn current(
    tx: &mut PgConnection,
    brokerage_id: Uuid,
    member_id: Uuid,
) -> sqlx::Result<Option<Current>> {
    sqlx::query_as(
        "SELECT version, role, active, pending, verified_by, verified_roster_member_id \
         FROM member.brokerage_membership_current WHERE brokerage_id = $1 AND member_id = $2",
    )
    .bind(brokerage_id)
    .bind(member_id)
    .fetch_optional(&mut *tx)
    .await
}

/// Whether `member_id` represents `brokerage_id` now.
async fn represents(
    tx: &mut PgConnection,
    brokerage_id: Uuid,
    member_id: Uuid,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.brokerage_membership_current \
         WHERE brokerage_id = $1 AND member_id = $2 AND active AND role = 'representative')",
    )
    .bind(brokerage_id)
    .bind(member_id)
    .fetch_one(&mut *tx)
    .await
}

impl Queries {
    /// Claims the office `registration_no` names for the member `zitadel_sub`, by the identity verification
    /// `token` redeems: its CI must be the member's own on record, and the roster must list its name in that office.
    /// The office's 대표 joins it (made on its first member); anyone else the roster lists there asks to join. A
    /// claim already standing adds no version.
    ///
    /// # Errors
    /// The store cannot be read or written, or the vault cannot make the CI's HMAC.
    // One claim's steps in order: splitting them would only pass their state around.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub async fn claim(
        &self,
        pool: &PgPool,
        broker: &VerifyRealEstateBroker,
        identity: Option<&dyn IdentityVerifier>,
        vault: &dyn Vault,
        zitadel_sub: &str,
        registration_no: &str,
        token: &str,
    ) -> anyhow::Result<Claim> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(Claim::NotAMember);
        };
        if self.claims_refused_today(pool, member_id).await? {
            return Ok(Claim::TooManyFailures);
        }
        let Some(identity) = identity else {
            return Ok(Claim::Unavailable);
        };
        let person = match identity.verify(zitadel_sub, token).await {
            Ok(person) => person,
            Err(IdentityError::Refused) => {
                return refuse(pool, member_id, Refusal::IdentityRefused).await
            }
            Err(IdentityError::Unavailable(why)) => {
                tracing::warn!(why, "the identity verification agency could not be asked");
                return Ok(Claim::Unavailable);
            }
        };
        let held: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT ci_hmac FROM member.identity_verification WHERE member_id = $1",
        )
        .bind(member_id)
        .fetch_optional(pool)
        .await?;
        let Some(held) = held else {
            return Ok(Claim::NotVerified);
        };
        if vault.identity(&person.ci).await? != held {
            return refuse(pool, member_id, Refusal::IdentityMismatch).await;
        }
        let Ok(query) = BrokerVerifyQuery::parse(&person.name, None, Some(registration_no)) else {
            return refuse(pool, member_id, Refusal::Invalid).await;
        };
        drop(person);
        let Ok(verification) = broker.execute(&query).await else {
            return Ok(Claim::Unavailable);
        };
        let Some(found) = verification.found else {
            let checked = verification
                .checked
                .iter()
                .map(|source| source.as_str())
                .collect();
            return refuse(pool, member_id, Refusal::NoMatch(checked)).await;
        };
        let Some(sigungu_code) = found.sigungu_code.as_deref() else {
            return Ok(Claim::OfficeNotInRoster);
        };
        if let Some(refusal) = ineligible(&found) {
            return refuse(pool, member_id, refusal).await;
        }
        let verified_by = if found.roster_member_id.is_some() {
            "registry"
        } else {
            "vworld_live"
        };
        let role = role(&found);
        let mut tx = pool.begin().await?;
        sqlx::query(
            "INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) VALUES ($1, $2, $3) \
             ON CONFLICT (sigungu_code, registration_no) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(sigungu_code)
        .bind(&found.registration_no)
        .execute(&mut *tx)
        .await?;
        let brokerage_id: Uuid = sqlx::query_scalar(
            "SELECT brokerage_id FROM member.brokerage WHERE sigungu_code = $1 AND registration_no = $2",
        )
        .bind(sigungu_code)
        .bind(&found.registration_no)
        .fetch_one(&mut *tx)
        .await?;
        let now = current(&mut tx, brokerage_id, member_id).await?;
        let holds = now.as_ref().is_some_and(|row| row.2);
        let waits = now.as_ref().is_some_and(|row| row.3 && row.1 == role);
        // The representative takes the place now; anyone else who holds one keeps it, and asks once.
        let (pending, standing) = if role == "representative" {
            (
                false,
                holds && now.as_ref().is_some_and(|row| row.1 == role),
            )
        } else {
            (true, holds || waits)
        };
        if !standing {
            sqlx::query(
                "INSERT INTO member.brokerage_membership_version \
                 (brokerage_id, member_id, version, role, active, pending, verified_by, verified_roster_member_id) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(brokerage_id)
            .bind(member_id)
            .bind(now.as_ref().map_or(1, |row| row.0 + 1))
            .bind(role)
            .bind(!pending)
            .bind(pending)
            .bind(verified_by)
            .bind(found.roster_member_id)
            .execute(&mut *tx)
            .await?;
            audit(
                &mut tx,
                if pending {
                    "brokerage.request"
                } else {
                    "brokerage.claim"
                },
                &format!("member:{member_id}"),
                &member_id.to_string(),
                &json!({ "brokerage_id": brokerage_id, "role": role }),
            )
            .await?;
        }
        let claimed = if pending && !holds {
            let statement = format!(
                "SELECT {} FROM member.brokerage_membership_current s \
                 WHERE s.brokerage_id = $1 AND s.member_id = $2",
                request_object("s")
            );
            Claim::Requested(
                sqlx::query_scalar(&statement)
                    .bind(brokerage_id)
                    .bind(member_id)
                    .fetch_one(&mut *tx)
                    .await?,
            )
        } else {
            Claim::Joined(
                sqlx::query_scalar(&self.membership)
                    .bind(brokerage_id)
                    .bind(member_id)
                    .fetch_one(&mut *tx)
                    .await?,
            )
        };
        tx.commit().await?;
        Ok(claimed)
    }

    /// The offices the sign-in token's member holds a place in now, or `None` when its person is no member.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn memberships(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
    ) -> anyhow::Result<Option<Vec<Value>>> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(None);
        };
        let statement = format!(
            "SELECT {} FROM member.brokerage_membership_current s \
             WHERE s.member_id = $1 AND s.active ORDER BY s.brokerage_id",
            crate::membership_object("s")
        );
        Ok(Some(
            sqlx::query_scalar(&statement)
                .bind(member_id)
                .fetch_all(pool)
                .await?,
        ))
    }

    /// The requests waiting in `brokerage_id`, the oldest first, when the member `zitadel_sub` represents it; `None`
    /// when they do not (or are no member). Each carries the requester's masked email (`contact_hint`), so the
    /// representative knows whom they let in; opening it is an audited read.
    ///
    /// # Errors
    /// The store cannot be read, or a requester's email cannot be opened.
    pub async fn requests(
        &self,
        pool: &PgPool,
        vault: &dyn Vault,
        zitadel_sub: &str,
        brokerage_id: Uuid,
    ) -> anyhow::Result<Option<Vec<Value>>> {
        use base64::Engine as _;
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(None);
        };
        let mut tx = pool.begin().await?;
        if !represents(&mut tx, brokerage_id, member_id).await? {
            return Ok(None);
        }
        let statement = format!(
            "SELECT {}, s.member_id, c.contact_id, encode(c.email, 'base64') \
             FROM member.brokerage_membership_current s \
             JOIN member.member_current v ON v.member_id = s.member_id AND v.left_at IS NULL \
             JOIN member.contact_current c ON c.contact_id = v.contact_id \
             WHERE s.brokerage_id = $1 AND s.pending ORDER BY s.recorded_at, s.member_id",
            request_object("s")
        );
        let rows: Vec<(Value, Uuid, Uuid, Option<String>)> = sqlx::query_as(&statement)
            .bind(brokerage_id)
            .fetch_all(&mut *tx)
            .await?;
        let mut requests = Vec::with_capacity(rows.len());
        for (mut request, requester, contact_id, sealed) in rows {
            let hint = match sealed {
                Some(sealed) => {
                    // Postgres's base64 breaks a line every 76 characters.
                    let sealed: String = sealed.split_whitespace().collect();
                    let sealed = base64::engine::general_purpose::STANDARD.decode(sealed)?;
                    email_hint(&vault.open(requester, "email", contact_id, &sealed).await?)
                }
                None => None,
            };
            request["contact_hint"] = Value::from(hint);
            requests.push(request);
        }
        if !requests.is_empty() {
            let members: Vec<&Value> = requests
                .iter()
                .map(|request| &request["member_id"])
                .collect();
            audit(
                &mut tx,
                "brokerage.requests_read",
                &format!("member:{member_id}"),
                &brokerage_id.to_string(),
                &json!({ "attributes": ["contact_hint"], "member_ids": members }),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(Some(requests))
    }

    /// The representative `zitadel_sub` approves or refuses `member_id`'s request to join `brokerage_id`: the next
    /// version names them, and one audit event records it.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn decide(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
        brokerage_id: Uuid,
        member_id: Uuid,
        approve: bool,
    ) -> anyhow::Result<Decision> {
        let Some(representative) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(Decision::NotRepresentative);
        };
        let mut tx = pool.begin().await?;
        if !represents(&mut tx, brokerage_id, representative).await? {
            return Ok(Decision::NotRepresentative);
        }
        let Some((version, role, _, true, verified_by, roster_row)) =
            current(&mut tx, brokerage_id, member_id).await?
        else {
            return Ok(Decision::NoRequest);
        };
        sqlx::query(
            "INSERT INTO member.brokerage_membership_version \
             (brokerage_id, member_id, version, role, active, pending, verified_by, verified_roster_member_id, decided_by) \
             VALUES ($1, $2, $3, $4, $5, false, $6, $7, $8)",
        )
        .bind(brokerage_id)
        .bind(member_id)
        .bind(version + 1)
        .bind(&role)
        .bind(approve)
        .bind(verified_by)
        .bind(roster_row)
        .bind(representative)
        .execute(&mut *tx)
        .await?;
        audit(
            &mut tx,
            if approve {
                "brokerage.approve"
            } else {
                "brokerage.refuse"
            },
            &format!("member:{representative}"),
            &member_id.to_string(),
            &json!({ "brokerage_id": brokerage_id, "role": role }),
        )
        .await?;
        let decision = if approve {
            Decision::Approved(
                sqlx::query_scalar(&self.membership)
                    .bind(brokerage_id)
                    .bind(member_id)
                    .fetch_one(&mut *tx)
                    .await?,
            )
        } else {
            Decision::Refused
        };
        tx.commit().await?;
        Ok(decision)
    }
}

/// Counts a refused claim against the member's day, with its audit event, and answers it.
async fn refuse(pool: &PgPool, member_id: Uuid, refusal: Refusal) -> anyhow::Result<Claim> {
    let mut tx = pool.begin().await?;
    sqlx::query("INSERT INTO member.brokerage_claim_failure (member_id) VALUES ($1)")
        .bind(member_id)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        "brokerage.claim_refused",
        &format!("member:{member_id}"),
        &member_id.to_string(),
        &json!({ "outcome": refusal.outcome() }),
    )
    .await?;
    tx.commit().await?;
    Ok(Claim::Refused(refusal))
}

/// `POST /v1/members/me/brokerages`: claims the office the roster finds the verified member in.
pub async fn claim(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<BrokerageClaim>,
) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    let claimed = state
        .queries
        .claim(
            &state.pool,
            &state.broker,
            state.identity.as_deref(),
            state.vault.as_ref(),
            &subject,
            &body.registration_no,
            &body.identity_token,
        )
        .await;
    let outcome = claimed.as_ref().map_or("failed", Claim::outcome);
    tracing::info!(outcome, "an office claim");
    match claimed {
        Ok(Claim::Joined(membership)) => Json(membership).into_response(),
        Ok(Claim::Requested(request)) => (StatusCode::ACCEPTED, Json(request)).into_response(),
        Ok(Claim::NotAMember) => StatusCode::NOT_FOUND.into_response(),
        Ok(Claim::NotVerified) => StatusCode::FORBIDDEN.into_response(),
        Ok(Claim::TooManyFailures) => StatusCode::TOO_MANY_REQUESTS.into_response(),
        Ok(Claim::Unavailable) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        Ok(Claim::Refused(refusal)) => {
            let mut refused = json!({ "result": refusal.outcome() });
            if let Refusal::NoMatch(checked) = refusal {
                refused["checked"] = json!(checked);
            }
            (StatusCode::UNPROCESSABLE_ENTITY, Json(refused)).into_response()
        }
        Ok(Claim::OfficeNotInRoster) => StatusCode::CONFLICT.into_response(),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "an office claim failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// `GET /v1/members/me/brokerages/{brokerage_id}/requests`: the requests the office's representative decides.
/// `GET /v1/members/me/brokerages`: the offices the caller holds a place in now (no personal value).
pub async fn memberships(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    match state.queries.memberships(&state.pool, &subject).await {
        Ok(Some(memberships)) => Json(memberships).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the member's offices read failed"
            );
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub async fn requests(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(brokerage_id): Path<Uuid>,
) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    match state
        .queries
        .requests(&state.pool, state.vault.as_ref(), &subject, brokerage_id)
        .await
    {
        Ok(Some(requests)) => Json(requests).into_response(),
        Ok(None) => StatusCode::FORBIDDEN.into_response(),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the office requests read failed"
            );
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// `POST /v1/members/me/brokerages/{brokerage_id}/requests/{member_id}`: the representative approves or refuses.
pub async fn decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((brokerage_id, member_id)): Path<(Uuid, Uuid)>,
    Json(decision): Json<BrokerageDecision>,
) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    match state
        .queries
        .decide(
            &state.pool,
            &subject,
            brokerage_id,
            member_id,
            decision.approve,
        )
        .await
    {
        Ok(Decision::Approved(membership)) => Json(membership).into_response(),
        Ok(Decision::Refused) => StatusCode::NO_CONTENT.into_response(),
        Ok(Decision::NotRepresentative) => StatusCode::FORBIDDEN.into_response(),
        Ok(Decision::NoRequest) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "an office decision failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The `OpenAPI` paths of a member's office.
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let (unsigned, no_member, unavailable) = (unsigned(), no_member(), unavailable());
    let Value::Object(paths) = json!({
        "/v1/members/me/brokerages": {
            "get": {
                "operationId": "myBrokerages",
                "summary": "부른 회원이 지금 소속된 사무소들(대표·소속, 승인 기다리는 신청은 빼고).",
                "security": [{ "memberToken": [] }],
                "responses": {
                    "200": list("지금의 소속.", "BrokerageMembership"),
                    "401": unsigned,
                    "404": no_member,
                    "503": unavailable
                }
            },
            "post": {
                "operationId": "claimBrokerage",
                "summary": "사무소 들기: 본인인증 실명과 등록번호로 중개사 명부에서 본인을 찾는다. 명부의 그 사무소 대표면 대표로 들고, 소속공인중개사·중개보조원이면 대표의 승인을 기다린다. 이미 그렇게 서 있으면 그대로 답한다.",
                "security": [{ "memberToken": [] }],
                "requestBody": body("BrokerageClaim"),
                "responses": {
                    "200": answer("지금의 소속.", "BrokerageMembership"),
                    "202": answer("대표의 승인을 기다리는 신청.", "BrokerageRequest"),
                    "401": unsigned,
                    "403": { "description": "본인인증한 회원이 아니다(비교할 본인인증 기록이 없다)." },
                    "404": no_member,
                    "409": { "description": "실시간 등록부에서만 찾았다. 명부에 사무소가 오른 뒤(하루 이틀) 다시 든다." },
                    "422": { "description": "거절했다(result: invalid 등록번호가 틀림, identity_refused 본인인증 토큰을 받지 않음, identity_mismatch 본인인증이 이 회원의 것이 아님, no_match 명부의 그 사무소에 그 실명이 없음, office_not_open 명부의 그 사무소가 영업중이 아님, assistant 명부가 그 사람을 중개보조원으로 둠: 공인중개사법 제18조의2로 매물을 광고할 수 없다). 하루 실패 수에 센다." },
                    "429": { "description": "지난 하루 거절이 너무 많다(x-member.claims.failures_per_day). 본인인증을 묻지도 않는다." },
                    "503": { "description": "로그인 토큰의 서명 키, 본인인증 기관이나 명부를 읽지 못했다." }
                }
            }
        },
        "/v1/members/me/brokerages/{brokerage_id}/requests": {
            "get": {
                "operationId": "brokerageRequests",
                "summary": "대표가 받거나 거절할 소속 신청, 오래된 것부터. 이름은 싣지 않는다.",
                "security": [{ "memberToken": [] }],
                "parameters": [uuid_parameter("brokerage_id")],
                "responses": {
                    "200": list("기다리는 신청.", "BrokerageRequest"),
                    "401": unsigned,
                    "403": { "description": "이 사무소의 대표가 아니다." },
                    "503": unavailable
                }
            }
        },
        "/v1/members/me/brokerages/{brokerage_id}/requests/{member_id}": {
            "post": {
                "operationId": "decideBrokerageRequest",
                "summary": "대표가 소속 신청 하나를 받거나 거절한다. 감사 기록 하나를 남긴다.",
                "security": [{ "memberToken": [] }],
                "parameters": [uuid_parameter("brokerage_id"), uuid_parameter("member_id")],
                "requestBody": body("BrokerageDecision"),
                "responses": {
                    "200": answer("받았다: 그 회원의 지금 소속.", "BrokerageMembership"),
                    "204": { "description": "거절했다." },
                    "401": unsigned,
                    "403": { "description": "이 사무소의 대표가 아니다." },
                    "404": { "description": "그 회원의 신청이 이 사무소에 없다." },
                    "503": unavailable
                }
            }
        }
    }) else {
        unreachable!("a JSON object literal")
    };
    paths
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_email_shows_its_first_letters_and_its_top_level_domain() {
        assert_eq!(
            super::email_hint("hong@mail.example.invalid").as_deref(),
            Some("h***@m***.invalid")
        );
        assert_eq!(
            super::email_hint("a@b.example.org").as_deref(),
            Some("a***@b***.org")
        );
        assert_eq!(super::email_hint("no-at-sign"), None);
        assert_eq!(super::email_hint("@example.invalid"), None);
        assert_eq!(super::email_hint("x@localhost"), None);
    }

    #[test]
    fn a_roster_row_names_the_members_role() {
        let found = |kind: &str, position: &str| catalog_domain::real_estate_broker::BrokerMatch {
            member_kind_name: Some(kind.to_owned()),
            position_name: Some(position.to_owned()),
            registration_no: "99999-2099-00001".to_owned(),
            office_name: None,
            office_status_name: None,
            data_reference_date: None,
            sigungu_code: Some("99999".to_owned()),
            roster_member_id: Some(1),
        };
        assert_eq!(super::role(&found("공인중개사", "대표")), "representative");
        assert_eq!(super::role(&found("공인중개사", "일반")), "broker");
        assert_eq!(super::role(&found("중개인", "일반")), "broker");
        assert_eq!(super::role(&found("중개보조원", "일반")), "assistant");
    }

    #[test]
    fn only_an_open_office_takes_a_broker_and_never_an_assistant() {
        use super::Refusal;
        let found =
            |kind: &str, status: Option<&str>| catalog_domain::real_estate_broker::BrokerMatch {
                member_kind_name: Some(kind.to_owned()),
                position_name: Some("일반".to_owned()),
                registration_no: "99999-2099-00001".to_owned(),
                office_name: None,
                office_status_name: status.map(str::to_owned),
                data_reference_date: None,
                sigungu_code: Some("99999".to_owned()),
                roster_member_id: Some(1),
            };
        assert_eq!(
            super::ineligible(&found("공인중개사", Some("영업중"))),
            None
        );
        assert_eq!(
            super::ineligible(&found("공인중개사", Some("휴업"))),
            Some(Refusal::OfficeNotOpen)
        );
        assert_eq!(
            super::ineligible(&found("공인중개사", Some("업무정지"))),
            Some(Refusal::OfficeNotOpen)
        );
        assert_eq!(
            super::ineligible(&found("공인중개사", None)),
            Some(Refusal::OfficeNotOpen)
        );
        assert_eq!(
            super::ineligible(&found("중개보조원", Some("영업중"))),
            Some(Refusal::Assistant)
        );
    }
}
