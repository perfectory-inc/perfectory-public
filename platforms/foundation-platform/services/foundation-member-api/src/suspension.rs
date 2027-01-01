//! Staff suspend a member until a day, or with no end, for one of the reasons in [`Rule`], and
//! lift it. They hold an `x-member.suspension_staff` role.
//!
//! The store decides, and a day that is past needs no one to lift it: `member.acting_member` leaves a suspended member
//! out, so their next request is refused, here and in every service that asks who the caller is. They still sign in, see
//! why and until when, see what is theirs, take a consent back, write to us and leave. Each decision is kept with who and
//! why; the audit event names its version, never the note. Who leaves suspended and joins again is suspended to the same
//! day ([`carry`]).

use axum::extract::State;
use chrono::{DateTime, Utc};
use foundation_shared_kernel::MemberId;
use serde::{Deserialize, Serialize};
use serde_json::json;
use service_shell::{commit, Caller, Json, Path, Staff};
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;

use crate::staff::evidence;
use crate::{audit, erasure, refusal::Reason, Answer, AppState};

/// 회원을 정지한 까닭.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = SuspensionRule)]
pub enum Rule {
    /// 허위·과장 매물, 남의 매물 복제.
    FalseListing,
    /// 남의 이름을 쓰거나 인증을 속이려 함.
    Impersonation,
    /// 자동화된 수단으로 정보를 대량 수집.
    Scraping,
    /// 서비스 운영 방해.
    Disruption,
    /// 다른 이용자의 개인정보 수집·공개.
    PersonalData,
    /// 사기로 의심되는 행동.
    Fraud,
    /// 욕설이나 괴롭힘.
    Abuse,
}

/// 회원의 지금 정지.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Suspension {
    /// 끝나는 때. 끝이 없으면 null.
    #[schema(required = true)]
    pub until: Option<DateTime<Utc>>,
    /// 까닭. 까닭을 적기 전의 정지면 null.
    #[schema(required = true)]
    pub rule: Option<Rule>,
}

/// 직원이 회원을 정지한다. 이미 정지된 회원이면 끝나는 때와 까닭이 이것으로 바뀐다.
// No `Debug`: the note may name a person.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewSuspension {
    /// 끝나는 때. 그때가 지나면 저절로 풀린다. 끝을 두지 않으면 null.
    #[schema(required = true)]
    pub until: Option<DateTime<Utc>>,
    /// 까닭. 회원에게 보인다.
    pub rule: Rule,
    /// 직원의 메모. 회원에게 보이지 않는다. 개인정보(실명·연락처)는 적지 않는다.
    #[schema(min_length = 1, max_length = 2000)]
    pub note: String,
}

/// 직원이 정지를 푼다.
// No `Debug`: the note may name a person.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EndedSuspension {
    /// 직원의 메모. 회원에게 보이지 않는다.
    #[schema(min_length = 1, max_length = 2000)]
    pub note: String,
}

/// The suspension of `member_id`, a member who may have left, as it stands now.
///
/// # Errors
/// The store cannot be read.
pub async fn now(
    reads: &mut PgConnection,
    member_id: MemberId,
) -> sqlx::Result<Option<Suspension>> {
    let row: Option<(Option<DateTime<Utc>>, Option<Rule>)> = sqlx::query_as(
        "SELECT nullif(suspended_until, 'infinity'), suspension_rule FROM member.member \
         WHERE member_id = $1 AND suspended_until > now()",
    )
    .bind(member_id)
    .fetch_optional(reads)
    .await?;
    Ok(row.map(|(until, rule)| Suspension { until, rule }))
}

/// Records what `staff` decided of `member_id`: `suspension`, or its end. Whether they are a member, one who left and
/// may come back too; an end of none is not recorded.
///
/// # Errors
/// The store cannot be read or written.
pub async fn decide(
    pool: &PgPool,
    staff: &str,
    member_id: MemberId,
    suspension: Option<&Suspension>,
    note: &str,
) -> sqlx::Result<bool> {
    let mut tx = pool.begin().await?;
    // Not while their rows go: the suspension would be missing from what is kept of them.
    erasure::lock(&mut tx, member_id).await?;
    // Who left may come back, or join again, only by their verification.
    let here: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.member m \
         WHERE m.member_id = $1 AND m.version IS NOT NULL AND m.member_id <> member.canary_id() \
         AND (m.left_at IS NULL OR EXISTS \
             (SELECT FROM member.identity_verification v WHERE v.member_id = m.member_id)))",
    )
    .bind(member_id)
    .fetch_one(&mut *tx)
    .await?;
    if !here {
        return Ok(false);
    }
    if suspension.is_none() && now(&mut tx, member_id).await?.is_none() {
        return Ok(true);
    }
    let version: i32 = sqlx::query_scalar(
        "INSERT INTO member.member_suspension \
             (member_id, version, suspended, suspended_until, rule, staff_subject, reason) \
         SELECT $1, coalesce(max(version), 0) + 1, $2, CASE WHEN $2 THEN coalesce($3, 'infinity') END, $4, $5, $6 \
         FROM member.member_suspension WHERE member_id = $1 RETURNING version",
    )
    .bind(member_id)
    .bind(suspension.is_some())
    .bind(suspension.and_then(|suspension| suspension.until))
    .bind(suspension.and_then(|suspension| suspension.rule))
    .bind(staff)
    .bind(note)
    .fetch_one(&mut *tx)
    .await?;
    audit(
        &mut tx,
        if suspension.is_some() {
            "member.staff_suspend"
        } else {
            "member.staff_restore"
        },
        &format!("staff:{staff}"),
        &member_id.to_string(),
        &json!({ "version": version, "reason": true }),
    )
    .await?;
    commit(tx).await?;
    Ok(true)
}

/// Suspends `member_id`, now the person whose CI's HMAC is `ci_hmac`, as that person was when they left before, unless
/// they are suspended for as long already.
///
/// # Errors
/// The store cannot be read or written.
pub(crate) async fn carry(
    tx: &mut PgConnection,
    member_id: MemberId,
    ci_hmac: &[u8],
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.member_suspension \
             (member_id, version, suspended, suspended_until, rule, staff_subject, reason) \
         SELECT m.member_id, (SELECT coalesce(max(version), 0) + 1 FROM member.member_suspension WHERE member_id = $1), \
                true, l.suspended_until, l.suspension_rule, 'service', 'rejoined' \
         FROM member.left_identity l JOIN member.member m ON m.member_id = $1 \
         WHERE l.ci_hmac = $2 AND l.suspended_until > greatest(now(), m.suspended_until) \
         ORDER BY l.left_at DESC LIMIT 1",
    )
    .bind(member_id)
    .bind(ci_hmac)
    .execute(tx)
    .await?;
    Ok(())
}

/// 직원이 회원을 정한 날까지, 또는 끝 없이 정지한다. 다음 요청부터 그 회원은 보기만 하고 새로 하는 일은 모두 거절된다. 로그인은 되어 까닭과 끝나는 날을 보고, 내 정보·동의·문의·탈퇴는 그대로 쓴다. 감사 기록에는 메모가 남지 않는다.
#[utoipa::path(
    post,
    path = "/v1/staff/members/{member_id}/suspension",
    operation_id = "staffSuspendMember",
    params(("member_id" = Uuid, Path)),
    request_body = NewSuspension,
    responses(
        (status = 200, description = "지금의 정지.", body = Suspension),
        (status = 404, description = "그런 회원이 없다."),
        (status = 422, description = "code: evidence_invalid 메모가 비었거나 2000자를 넘는다, suspension_over 끝나는 때가 이미 지났다."),
    )
)]
pub(crate) async fn suspend(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(member_id): Path<MemberId>,
    Json(NewSuspension { until, rule, note }): Json<NewSuspension>,
) -> Answer<Json<Suspension>> {
    let note = evidence(&note).ok_or(Reason::EvidenceInvalid)?;
    if until.is_some_and(|until| until <= Utc::now()) {
        return Err(Reason::SuspensionOver.into());
    }
    let suspension = Suspension {
        until,
        rule: Some(rule),
    };
    let found = decide(
        &state.pool,
        &caller.staff_id,
        member_id,
        Some(&suspension),
        note,
    )
    .await?;
    if !found {
        return Err(Reason::NoSuchMember.into());
    }
    Ok(Json(suspension))
}

/// 직원이 정지를 푼다. 정지되지 않은 회원이면 아무것도 바뀌지 않는다.
#[utoipa::path(
    post,
    path = "/v1/staff/members/{member_id}/suspension/end",
    operation_id = "staffEndSuspension",
    params(("member_id" = Uuid, Path)),
    request_body = EndedSuspension,
    responses(
        (status = 204, description = "정지되어 있지 않다."),
        (status = 404, description = "그런 회원이 없다."),
        (status = 422, description = "메모가 비었거나 2000자를 넘는다."),
    )
)]
pub(crate) async fn end(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(member_id): Path<MemberId>,
    Json(EndedSuspension { note }): Json<EndedSuspension>,
) -> Answer<axum::http::StatusCode> {
    let note = evidence(&note).ok_or(Reason::EvidenceInvalid)?;
    if !decide(&state.pool, &caller.staff_id, member_id, None, note).await? {
        return Err(Reason::NoSuchMember.into());
    }
    Ok(axum::http::StatusCode::NO_CONTENT)
}
