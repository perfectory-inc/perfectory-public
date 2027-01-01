//! What a member or an agent often writes, kept for them to pick from: a list each reads and changes whole.

use axum::extract::State;
use serde::{Deserialize, Serialize};
use service_shell::{Caller, Json, Member, MemberEvenSuspended, Staff};
use utoipa::{
    openapi::schema::{Array, ArrayBuilder, ObjectBuilder, Type},
    ToSchema,
};

use crate::{refusal::Reason, Answer, AppState};

/// The vault's column of a member's list.
const COLUMN: &str = "saved_reply";
/// The most of a list.
const MOST: usize = 20;
/// The most characters of each.
const LONGEST: usize = 1000;

/// 자주 쓰는 말들, 적어 둔 차례로.
// No `Debug`: a person's words.
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SavedReplies {
    /// 말들.
    #[schema(schema_with = told)]
    pub texts: Vec<String>,
}

/// How the document tells [`SavedReplies`]: the macro has no words for the length of each.
fn told() -> Array {
    let each = ObjectBuilder::new()
        .schema_type(Type::String)
        .min_length(Some(1))
        .max_length(Some(LONGEST));
    ArrayBuilder::new()
        .items(each)
        .max_items(Some(MOST))
        .description(Some("말들."))
        .build()
}

/// `new` as it is kept: each trimmed, something and not too much.
fn kept(new: &SavedReplies) -> Result<Vec<String>, Reason> {
    let texts: Vec<String> = new
        .texts
        .iter()
        .map(|text| text.trim().to_owned())
        .collect();
    let fits = |text: &String| (1..=LONGEST).contains(&text.chars().count());
    if texts.len() > MOST || !texts.iter().all(fits) {
        return Err(Reason::ValuesInvalid);
    }
    Ok(texts)
}

/// 내가 자주 쓰는 말들.
#[utoipa::path(
    get,
    path = "/v1/me/saved-replies",
    operation_id = "mySavedReplies",
    responses((status = 200, description = "말들. 적어 둔 것이 없으면 비었다.", body = SavedReplies))
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
) -> Answer<Json<SavedReplies>> {
    let member_id = caller.member_id;
    let sealed: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT texts FROM member.saved_reply WHERE member_id = $1")
            .bind(member_id)
            .fetch_optional(&state.pool)
            .await?;
    let texts = match sealed {
        Some(sealed) => {
            let texts = state
                .vault
                .open(member_id, COLUMN, member_id.as_uuid(), &sealed)
                .await?;
            serde_json::from_str(&texts).map_err(anyhow::Error::from)?
        }
        None => Vec::new(),
    };
    Ok(Json(SavedReplies { texts }))
}

/// 내가 자주 쓰는 말들을 이 목록으로 바꾼다. 하나를 더하거나 고치거나 지울 때도 목록을 통째로 보낸다.
#[utoipa::path(
    put,
    path = "/v1/me/saved-replies",
    operation_id = "changeSavedReplies",
    request_body = SavedReplies,
    responses(
        (status = 200, description = "바꾼 말들.", body = SavedReplies),
        (status = 422, description = "20개가 넘거나, 비었거나 1000자가 넘는 말이 있다."),
    )
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Json(new): Json<SavedReplies>,
) -> Answer<Json<SavedReplies>> {
    let member_id = caller.member_id;
    let texts = kept(&new)?;
    let told = serde_json::to_string(&texts).map_err(anyhow::Error::from)?;
    let sealed = state
        .vault
        .seal(member_id, COLUMN, member_id.as_uuid(), &told)
        .await?;
    sqlx::query(
        "INSERT INTO member.saved_reply (member_id, texts) VALUES ($1, $2) \
         ON CONFLICT (member_id) DO UPDATE SET texts = excluded.texts",
    )
    .bind(member_id)
    .bind(sealed)
    .execute(&state.pool)
    .await?;
    Ok(Json(SavedReplies { texts }))
}

/// 담당자 자신이 자주 쓰는 말들.
#[utoipa::path(
    get,
    path = "/v1/staff/saved-replies",
    operation_id = "staffSavedReplies",
    responses((status = 200, description = "말들. 적어 둔 것이 없으면 비었다.", body = SavedReplies))
)]
pub(crate) async fn staffs(
    State(state): State<AppState>,
    caller: Caller<Staff>,
) -> Answer<Json<SavedReplies>> {
    let texts: Option<Vec<String>> =
        sqlx::query_scalar("SELECT texts FROM member.staff_saved_reply WHERE staff_id = $1")
            .bind(&caller.staff_id)
            .fetch_optional(&state.pool)
            .await?;
    Ok(Json(SavedReplies {
        texts: texts.unwrap_or_default(),
    }))
}

/// 담당자 자신이 자주 쓰는 말들을 이 목록으로 바꾼다. 하나를 더하거나 고치거나 지울 때도 목록을 통째로 보낸다. 회원의 이름이나 연락처는 적지 않는다: 회원이 탈퇴해도 지워지지 않는다.
#[utoipa::path(
    put,
    path = "/v1/staff/saved-replies",
    operation_id = "staffChangeSavedReplies",
    request_body = SavedReplies,
    responses(
        (status = 200, description = "바꾼 말들.", body = SavedReplies),
        (status = 422, description = "20개가 넘거나, 비었거나 1000자가 넘는 말이 있다."),
    )
)]
pub(crate) async fn staff_change(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Json(new): Json<SavedReplies>,
) -> Answer<Json<SavedReplies>> {
    let texts = kept(&new)?;
    sqlx::query(
        "INSERT INTO member.staff_saved_reply (staff_id, texts) VALUES ($1, $2) \
         ON CONFLICT (staff_id) DO UPDATE SET texts = excluded.texts",
    )
    .bind(&caller.staff_id)
    .bind(&texts)
    .execute(&state.pool)
    .await?;
    Ok(Json(SavedReplies { texts }))
}

#[cfg(test)]
mod tests {
    use super::{kept, SavedReplies, LONGEST, MOST};

    #[test]
    fn a_list_is_short_and_each_of_it_says_something() {
        let of = |text: &str, count| {
            let texts = vec![text.to_owned(); count];
            kept(&SavedReplies { texts }).ok()
        };
        assert_eq!(of(" 합성 말\n", 1), Some(vec!["합성 말".to_owned()]));
        assert_eq!(of("", 0), Some(Vec::new()));
        assert_eq!(of("가", MOST).map(|kept| kept.len()), Some(MOST));
        assert!(of("가", MOST + 1).is_none());
        assert!(of(" ", 1).is_none());
        assert!(of(&"가".repeat(LONGEST), 1).is_some());
        assert!(of(&"가".repeat(LONGEST + 1), 1).is_none());
    }
}
