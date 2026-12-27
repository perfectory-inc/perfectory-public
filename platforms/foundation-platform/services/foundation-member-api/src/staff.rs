//! What staff do whoever the member is: find one by e-mail or phone, and leave a trace of every look and sign-in.

use std::collections::{BTreeMap, BTreeSet};

use axum::{extract::State, http::StatusCode};
use futures_util::{stream, StreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use service_shell::{Caller, Json, Staff};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::vault::{found_by, Vault};
use crate::{audit, contract, refusal::Reason, Answer, AppState, Queries};

/// The body of a lookup (`StaffMemberLookup`). No `Debug`: it holds an e-mail or a phone number.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffMemberLookup {
    /// The e-mail or the phone number they gave.
    pub contact: String,
}

/// The body of a session's note (`StaffSession`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffSession {
    /// What the staff member did.
    pub event: SessionEvent,
}

/// What a staff member did with their console session.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionEvent {
    /// Signed in.
    SignIn,
    /// Signed out.
    SignOut,
}

/// The memo, trimmed, when the contract takes it (1 to 2000 characters).
pub(crate) fn evidence(memo: &str) -> Option<&str> {
    let memo = memo.trim();
    (1..=2000).contains(&memo.chars().count()).then_some(memo)
}

/// Whether `member_id` is a member now (not left), the canary aside.
pub(crate) async fn is_member(tx: &mut sqlx::PgConnection, member_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.member_current \
         WHERE member_id = $1 AND left_at IS NULL AND member_id <> member.canary_id())",
    )
    .bind(member_id)
    .fetch_one(&mut *tx)
    .await
}

impl Queries {
    /// The members whose contact holds `contact`, an e-mail or a phone, now, found by its keyed hash; the read is audited
    /// as `staff`'s.
    ///
    /// # Errors
    /// The vault cannot hash it, or the store cannot be read or written.
    pub async fn staff_lookup(
        &self,
        pool: &PgPool,
        vault: &dyn Vault,
        staff: &str,
        contact: &str,
    ) -> anyhow::Result<Vec<Uuid>> {
        let lookup = vault.lookup(contact).await?;
        let mut tx = pool.begin().await?;
        let members: Vec<Uuid> = sqlx::query_scalar(
            "SELECT m.member_id FROM member.contact_version c \
             JOIN member.member m ON m.member_id = c.member_id AND m.contact_id = c.contact_id \
             WHERE (c.phone_lookup = $1 OR c.email_lookup = $1) AND m.left_at IS NULL \
             AND m.member_id <> member.canary_id() \
             AND NOT EXISTS (SELECT FROM member.contact_version later \
                             WHERE later.contact_id = c.contact_id AND later.version > c.version) \
             ORDER BY m.member_id",
        )
        .bind(&lookup)
        .fetch_all(&mut *tx)
        .await?;
        audit(
            &mut tx,
            "staff.member_lookup",
            &format!("staff:{staff}"),
            if contact.contains('@') {
                "email"
            } else {
                "phone"
            },
            &json!({ "member_ids": members }),
        )
        .await?;
        tx.commit().await?;
        tell_of_many(pool, staff).await;
        Ok(members)
    }
}

/// How many members' names are opened at once.
const NAMES_AT_ONCE: usize = 10;

/// A member's id, contact and the name on it, sealed.
type Sealed = (Uuid, Uuid, Option<Vec<u8>>);

/// The names of `members` who have one, as every staff screen shows them.
///
/// One that does not open is left out and logged, never the screen's failure.
///
/// # Errors
/// The store cannot be read.
pub async fn names(
    pool: &PgPool,
    vault: &dyn Vault,
    members: BTreeSet<Uuid>,
) -> sqlx::Result<BTreeMap<Uuid, String>> {
    let members: Vec<Uuid> = members.into_iter().collect();
    let sealed: Vec<Sealed> = sqlx::query_as(
        "SELECT v.member_id, v.contact_id, \
                (SELECT c.name FROM member.contact_current c WHERE c.contact_id = v.contact_id) \
         FROM member.member_current v \
         WHERE v.member_id = ANY ($1) AND v.left_at IS NULL AND v.contact_id IS NOT NULL",
    )
    .bind(&members)
    .fetch_all(pool)
    .await?;
    // Gathered first: a stream of a closure over borrowed names is not `Send` to the compiler.
    let opening: Vec<_> = sealed
        .into_iter()
        .filter_map(|(member_id, contact_id, name)| Some((member_id, contact_id, name?)))
        .map(|(member_id, contact_id, name)| async move {
            let opened = vault.open(member_id, "name", contact_id, &name).await;
            if let Err(error) = &opened {
                tracing::warn!(%member_id, error = format!("{error:#}"), "a member's name was not opened");
            }
            Some((member_id, opened.ok()?))
        })
        .collect();
    let opened: Vec<Option<(Uuid, String)>> = stream::iter(opening)
        .buffer_unordered(NAMES_AT_ONCE)
        .collect()
        .await;
    Ok(opened.into_iter().flatten().collect())
}

/// The most members one staff member opens within an hour (their papers, contact, claims or words) before it is told.
const OPENED_AN_HOUR: i64 = 60;
/// The most they see within a day, the names of a list among them.
const SEEN_A_DAY: i64 = 300;

/// Tells, as an ERROR that the log's alarm watches, of a staff member who saw more members than work shows anyone.
///
/// Someone else may be using their account (README 「직원이 회원을 너무 많이 볼 때」). It refuses nothing, and says once an
/// hour or a day who and how many, not whom. A look names its members in its audit event's `member_id` or `member_ids`.
pub async fn tell_of_many(pool: &PgPool, staff: &str) {
    if let Err(error) = count_seen(pool, staff).await {
        let error = format!("{error:#}");
        tracing::warn!(error, "whom a staff member saw was not counted");
    }
}

async fn count_seen(pool: &PgPool, staff: &str) -> anyhow::Result<()> {
    let actor = format!("staff:{staff}");
    let (opened, seen, told_hour, told_day): (i64, i64, bool, bool) = sqlx::query_as(
        "WITH look AS MATERIALIZED ( \
             SELECT occurred_at, action, after FROM member.audit_event \
             WHERE actor_subject = $1 AND occurred_at > now() - interval '1 day' AND action LIKE 'staff.%' \
         ), saw AS ( \
             SELECT look.occurred_at, look.action, whom.member_id FROM look CROSS JOIN LATERAL ( \
                 SELECT look.after->>'member_id' AS member_id \
                 UNION ALL SELECT jsonb_array_elements_text(look.after->'member_ids') \
             ) whom WHERE whom.member_id IS NOT NULL \
         ) \
         SELECT count(DISTINCT member_id) FILTER (WHERE occurred_at > now() - interval '1 hour' \
                    AND action NOT IN ('staff.documents_read', 'staff.conversation_list')), \
                count(DISTINCT member_id), \
                EXISTS (SELECT FROM look WHERE action = 'staff.saw_many' AND after->>'within' = 'hour' \
                        AND occurred_at > now() - interval '1 hour'), \
                EXISTS (SELECT FROM look WHERE action = 'staff.saw_many' AND after->>'within' = 'day') \
         FROM saw",
    )
    .bind(&actor)
    .fetch_one(pool)
    .await?;
    for (within, members, most, told) in [
        ("hour", opened, OPENED_AN_HOUR, told_hour),
        ("day", seen, SEEN_A_DAY, told_day),
    ] {
        if members > most && !told {
            tracing::error!(
                staff,
                members,
                within,
                "a staff member saw more members than work shows anyone"
            );
            let what = json!({ "within": within, "members": members });
            audit(
                &mut *pool.acquire().await?,
                "staff.saw_many",
                &actor,
                staff,
                &what,
            )
            .await?;
        }
    }
    Ok(())
}

/// Audits `staff`'s look at `object_id` (what they saw in `after`): a look that cannot be recorded is not answered.
///
/// # Errors
/// The audit event cannot be written.
pub async fn looked(
    pool: &PgPool,
    staff: &str,
    action: &str,
    object_id: &str,
    after: &Value,
) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    let actor = format!("staff:{staff}");
    audit(&mut tx, action, &actor, object_id, after).await?;
    tx.commit().await?;
    tell_of_many(pool, staff).await;
    Ok(())
}

/// 직원 콘솔이 직원의 로그인과 로그아웃을 감사 기록에 남긴다. 접속한 주소는 콘솔이 머리글로 보낸다.
#[utoipa::path(
    post,
    path = "/v1/staff/sessions",
    operation_id = "staffSession",
    request_body = contract::StaffSession,
    responses(
        (status = 204, description = "남겼다."),
        (status = 422, description = "event 가 아는 값이 아니다."),
    )
)]
pub(crate) async fn session(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Json(session): Json<StaffSession>,
) -> Answer<StatusCode> {
    let action = match session.event {
        SessionEvent::SignIn => "staff.sign_in",
        SessionEvent::SignOut => "staff.sign_out",
    };
    let staff = &caller.staff_id;
    looked(&state.pool, staff, action, staff, &json!({})).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 직원이 찾은 회원 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct FoundMember {
    /// 회원 id.
    pub member_id: Uuid,
    /// 회원의 이름. 회원 정보에 이름이 없으면 null.
    #[schema(required = true)]
    pub member_name: Option<String>,
}

/// 직원이 이메일이나 휴대폰 번호로 회원을 찾는다. 키 해시로만 비교하고, 찾은 것은 감사한다.
#[utoipa::path(
    post,
    path = "/v1/staff/members/lookup",
    operation_id = "staffMemberLookup",
    request_body = contract::StaffMemberLookup,
    responses(
        (status = 200, description = "그 이메일이나 번호를 지금 연락처로 가진 회원들.", body = [FoundMember]),
        (status = 422, description = "이메일도 번호도 아니다."),
    )
)]
pub(crate) async fn lookup(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Json(body): Json<StaffMemberLookup>,
) -> Answer<Json<Vec<FoundMember>>> {
    if found_by(&body.contact).is_empty() {
        return Err(Reason::ContactInvalid.into());
    }
    let vault = state.vault.as_ref();
    let found = state
        .queries
        .staff_lookup(&state.pool, vault, &caller.staff_id, &body.contact)
        .await?;
    let names = names(&state.pool, vault, found.iter().copied().collect()).await?;
    let member = |member_id| FoundMember {
        member_id,
        member_name: names.get(&member_id).cloned(),
    };
    Ok(Json(found.into_iter().map(member).collect()))
}

#[cfg(test)]
mod tests {
    use super::evidence;

    #[test]
    fn a_memo_is_trimmed_and_neither_empty_nor_past_its_length() {
        assert_eq!(evidence("  메모  "), Some("메모"));
        assert_eq!(evidence("   "), None);
        assert_eq!(evidence(&"가".repeat(2001)), None);
    }
}
