//! What staff do whoever the member is: find one by e-mail or phone, sign in and out, and what is kept of their looks.

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use axum::{extract::State, http::StatusCode};
use foundation_shared_kernel::{ContactId, MemberId};
use futures_util::{stream, StreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::json;
use service_shell::{
    audit::{InTheLog, Look, Looks},
    commit,
    request::met,
    Caller, Json, Staff,
};
use sqlx::PgPool;
use utoipa::ToSchema;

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
pub(crate) async fn is_member(
    tx: &mut sqlx::PgConnection,
    member_id: MemberId,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.member \
         WHERE member_id = $1 AND version IS NOT NULL AND left_at IS NULL AND member_id <> member.canary_id())",
    )
    .bind(member_id)
    .fetch_one(&mut *tx)
    .await
}

impl Queries {
    /// The members whose contact holds `contact`, an e-mail or a phone, now, found by its keyed hash.
    ///
    /// # Errors
    /// The vault cannot hash it, or the store cannot be read.
    pub async fn staff_lookup(
        &self,
        pool: &PgPool,
        vault: &dyn Vault,
        contact: &str,
    ) -> anyhow::Result<Vec<MemberId>> {
        let lookup = vault.lookup(contact).await?;
        let members: Vec<MemberId> = sqlx::query_scalar(
            "SELECT m.member_id FROM member.contact c \
             JOIN member.member m ON m.member_id = c.member_id AND m.contact_id = c.contact_id \
             WHERE (c.phone_lookup = $1 OR c.email_lookup = $1) AND m.left_at IS NULL \
             AND m.member_id <> member.canary_id() \
             ORDER BY m.member_id",
        )
        .bind(&lookup)
        .fetch_all(pool)
        .await?;
        // One who gave no name is found all the same.
        members.iter().copied().for_each(met);
        Ok(members)
    }
}

/// How many members' names are opened at once.
const NAMES_AT_ONCE: usize = 10;

/// A member's id, contact and the name on it, sealed.
type Sealed = (MemberId, ContactId, Option<Vec<u8>>);

/// The names of `members` who have one, as every staff screen shows them.
///
/// One that does not open is left out and logged, never the screen's failure.
///
/// # Errors
/// The store cannot be read.
pub async fn names(
    pool: &PgPool,
    vault: &dyn Vault,
    members: BTreeSet<MemberId>,
) -> sqlx::Result<BTreeMap<MemberId, String>> {
    let members: Vec<MemberId> = members.into_iter().collect();
    let sealed: Vec<Sealed> = sqlx::query_as(
        "SELECT m.member_id, c.contact_id, c.name FROM member.member m JOIN member.contact c USING (contact_id) \
         WHERE m.member_id = ANY ($1) AND m.left_at IS NULL",
    )
    .bind(&members)
    .fetch_all(pool)
    .await?;
    // Gathered first: a stream of a closure over borrowed names is not `Send` to the compiler.
    let opening: Vec<_> = sealed
        .into_iter()
        .filter_map(|(member_id, contact_id, name)| Some((member_id, contact_id, name?)))
        .map(|(member_id, contact_id, name)| async move {
            let opened = vault.open(member_id, "name", contact_id.as_uuid(), &name).await;
            if let Err(error) = &opened {
                tracing::warn!(%member_id, error = format!("{error:#}"), "a member's name was not opened");
            }
            Some((member_id, opened.ok()?))
        })
        .collect();
    let opened: Vec<Option<(MemberId, String)>> = stream::iter(opening)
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
async fn tell_of_many(pool: &PgPool, staff: &str) {
    if let Err(error) = count_seen(pool, staff).await {
        let error = format!("{error:#}");
        tracing::warn!(error, "whom a staff member saw was not counted");
    }
}

async fn count_seen(pool: &PgPool, staff: &str) -> anyhow::Result<()> {
    let (opened, seen, told_hour, told_day): (i64, i64, bool, bool) =
        sqlx::query_as("SELECT opened, seen, told_hour, told_day FROM member.seen_by_staff($1)")
            .bind(staff)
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
                &format!("staff:{staff}"),
                staff,
                &what,
            )
            .await?;
        }
    }
    Ok(())
}

/// Keeps staff's looks in the log, and tells of who saw more members than work shows anyone.
pub struct StaffLooks(InTheLog);

impl StaffLooks {
    /// Those kept in the store `pool`.
    #[must_use]
    pub const fn of(pool: PgPool) -> Self {
        Self(InTheLog {
            pool,
            source: "member",
            read: "staff.read",
            list: "staff.list",
        })
    }
}

#[async_trait]
impl Looks for StaffLooks {
    async fn keep(&self, look: &Look) -> anyhow::Result<()> {
        self.0.keep(look).await?;
        if !look.members.is_empty() {
            tell_of_many(&self.0.pool, &look.staff).await;
        }
        Ok(())
    }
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
    let mut tx = state.pool.begin().await?;
    audit(
        &mut tx,
        action,
        &format!("staff:{staff}"),
        staff,
        &json!({}),
    )
    .await?;
    commit(tx).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 직원이 찾은 회원 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct FoundMember {
    /// 회원 id.
    #[schema(value_type = uuid::Uuid)]
    pub member_id: MemberId,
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
    _: Caller<Staff>,
    Json(body): Json<StaffMemberLookup>,
) -> Answer<Json<Vec<FoundMember>>> {
    if found_by(&body.contact).is_empty() {
        return Err(Reason::ContactInvalid.into());
    }
    let vault = state.vault.as_ref();
    let found = state
        .queries
        .staff_lookup(&state.pool, vault, &body.contact)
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
