//! What a member, or their business, is called where their name is no one's to read. One is made at their first
//! conversation, and they may choose another.

use axum::extract::State;
use foundation_shared_kernel::{MemberId, OrganizationId};
use serde::{Deserialize, Serialize};
use service_shell::{commit, Caller, Json, Member, MemberEvenSuspended};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{refusal::Reason, Answer, AppState};

/// The most characters of an alias.
const MOST: usize = 20;

/// The two words an alias is made of.
const FIRST: [&str; 32] = [
    "맑은",
    "푸른",
    "고요한",
    "느긋한",
    "반듯한",
    "든든한",
    "산뜻한",
    "포근한",
    "너른",
    "깊은",
    "높은",
    "잔잔한",
    "단단한",
    "환한",
    "바른",
    "싱그러운",
    "꾸준한",
    "차분한",
    "씩씩한",
    "넉넉한",
    "부지런한",
    "슬기로운",
    "해맑은",
    "담백한",
    "우직한",
    "다정한",
    "또렷한",
    "시원한",
    "야무진",
    "아늑한",
    "말끔한",
    "올곧은",
];
const SECOND: [&str; 32] = [
    "느티나무",
    "바람",
    "언덕",
    "강물",
    "소나무",
    "들판",
    "바다",
    "아침",
    "새벽",
    "노을",
    "호수",
    "숲길",
    "돌담",
    "등대",
    "구름",
    "별빛",
    "햇살",
    "나루",
    "은행나무",
    "대나무",
    "참나무",
    "시냇물",
    "산마루",
    "오솔길",
    "보름달",
    "파도",
    "솔바람",
    "봄비",
    "단풍",
    "이슬",
    "잣나무",
    "마당",
];

/// An alias made of the random bits of `id`.
fn made(id: Uuid) -> String {
    let [.., first, second] = *id.as_bytes();
    let of = |words: [&'static str; 32], byte: u8| words[usize::from(byte) % words.len()];
    format!("{} {}", of(FIRST, first), of(SECOND, second))
}

/// The open business a member acts for: of several, the one they came to first.
///
/// # Errors
/// The store cannot be read.
pub async fn business_of(
    reads: &mut PgConnection,
    member_id: MemberId,
) -> sqlx::Result<Option<OrganizationId>> {
    sqlx::query_scalar(
        "SELECT m.organization_id FROM member.membership_current m JOIN member.organization_open USING (organization_id) \
         WHERE m.member_id = $1 AND m.kind = 'business' ORDER BY m.joined_at, m.organization_id LIMIT 1",
    )
    .bind(member_id)
    .fetch_optional(reads)
    .await
}

/// Gives `member_id`, or `organization_id` when it is a business, an alias unless they have one.
///
/// # Errors
/// The store cannot be written.
pub async fn give(
    tx: &mut PgConnection,
    member_id: Option<MemberId>,
    organization_id: Option<OrganizationId>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.alias (member_id, organization_id, name) SELECT $1, $2, $3 \
         WHERE $1 IS NOT NULL OR EXISTS (SELECT FROM member.organization WHERE organization_id = $2 AND kind = 'business') \
         ON CONFLICT DO NOTHING",
    )
    .bind(member_id)
    .bind(organization_id)
    .bind(made(Uuid::new_v4()))
    .execute(tx)
    .await?;
    Ok(())
}

/// 별명.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Alias {
    /// 별명. 아직 없으면 null: 첫 대화를 시작할 때 저절로 생긴다.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 사업자의 별명이다. 그 사업자의 모두가 이 별명으로 보인다.
    pub of_business: bool,
}

/// 새 별명.
#[derive(Clone, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewAlias {
    /// 별명. 상대에게 그대로 보인다.
    #[schema(min_length = 1, max_length = 20)]
    pub name: String,
}

/// 대화에서 상대에게 보이는 나의 별명. 인증한 사업자면 사업자의 별명이다.
#[utoipa::path(
    get,
    path = "/v1/me/alias",
    operation_id = "myAlias",
    responses((status = 200, description = "별명.", body = Alias))
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
) -> Answer<Json<Alias>> {
    let mut reads = state.pool.acquire().await?;
    let business = business_of(&mut reads, caller.member_id).await?;
    let name = sqlx::query_scalar(
        "SELECT name FROM member.alias WHERE organization_id = $2 OR ($2 IS NULL AND member_id = $1)",
    )
    .bind(caller.member_id)
    .bind(business)
    .fetch_optional(&mut *reads)
    .await?;
    Ok(Json(Alias {
        name,
        of_business: business.is_some(),
    }))
}

/// 별명을 바꾼다. 이미 나눈 대화에도 새 별명으로 보인다.
#[utoipa::path(
    put,
    path = "/v1/me/alias",
    operation_id = "changeAlias",
    request_body = NewAlias,
    responses(
        (status = 200, description = "새 별명.", body = Alias),
        (status = 422, description = "1자에서 20자가 아니다."),
    )
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Json(new): Json<NewAlias>,
) -> Answer<Json<Alias>> {
    let name = new.name.trim();
    if name.is_empty() || name.chars().count() > MOST {
        return Err(Reason::ValuesInvalid.into());
    }
    let mut tx = state.pool.begin().await?;
    let business = business_of(&mut tx, caller.member_id).await?;
    let member_id = business.is_none().then_some(caller.member_id);
    give(&mut tx, member_id, business).await?;
    sqlx::query("UPDATE member.alias SET name = $3 WHERE member_id = $1 OR organization_id = $2")
        .bind(member_id)
        .bind(business)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    commit(tx).await?;
    Ok(Json(Alias {
        name: Some(name.to_owned()),
        of_business: business.is_some(),
    }))
}

#[cfg(test)]
mod tests {
    use super::{made, FIRST, MOST, SECOND};
    use uuid::Uuid;

    #[test]
    fn every_alias_made_is_one_that_may_be_kept() {
        assert_eq!(made(Uuid::nil()), "맑은 느티나무");
        let longest = |words: [&str; 32]| words.iter().map(|word| word.chars().count()).max();
        assert!(longest(FIRST)
            .zip(longest(SECOND))
            .is_some_and(|(first, second)| first + 1 + second <= MOST));
    }
}
