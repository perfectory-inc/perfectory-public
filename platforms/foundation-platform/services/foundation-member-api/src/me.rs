//! What a sign-in is to us, and coming back.
//!
//! Anyone who signs in hears whether they are a member, one suspended (why, until when) or one who left (until when they
//! may come back). Only a request with their own sign-in says so: no one learns it of another.

use axum::{extract::State, http::StatusCode};
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use service_shell::{Caller, Json, SignedIn, Standing};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    claim::ClaimPapers,
    consent::{self, MEMBERSHIP},
    erasure, identity,
    refusal::Reason,
    suspension::{self, Suspension},
    synthetic, Answer, AppState,
};

/// 이 로그인이 지금 무엇인가.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SignInState {
    /// 아직 가입하지 않았다.
    None,
    /// 회원이다.
    Member,
    /// 정지된 회원이다.
    Suspended,
    /// 탈퇴했다.
    Left,
}

/// 이 로그인의 사람이 다른 일보다 먼저 답할 것.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AskFirst {
    /// 가입(`POST /v1/me`).
    SignUp,
    /// 돌아오기(`POST /v1/me/return`).
    ComeBack,
    /// 본인인증(`POST /v1/me/identity`). 그 앞에는 회원의 일을 하는 길이 `not_verified` 로 거절한다.
    Identity,
    /// 가입의 필수 약관(`GET /v1/me/consents/actions/membership` 의 `required`).
    Consents,
}

/// 이 로그인의 지금.
#[derive(Debug, Serialize, ToSchema)]
pub struct MyStanding {
    /// 무엇인가.
    pub state: SignInState,
    /// 먼저 물을 것 하나. 물을 것이 없거나 정지되었으면 null.
    #[schema(required = true)]
    pub ask_first: Option<AskFirst>,
    /// 본인인증을 가졌다. 옛 공짱에서 본인인증 없이 가져온 회원은 다음 로그인 때 한 번 받는다. 회원이 아니면 false.
    pub identity_verified: bool,
    /// 정지. 정지되지 않았으면 null.
    #[schema(required = true)]
    pub suspension: Option<Suspension>,
    /// 탈퇴한 회원이 이 때까지 본인확인을 하고 돌아올 수 있다. 탈퇴하지 않았으면 null.
    #[schema(required = true)]
    pub may_return_until: Option<DateTime<Utc>>,
    /// 탈퇴하면 이 날수 안에 다시 로그인해 본인인증하고 돌아올 수 있다. 탈퇴할 때 본인인증이 없던 회원은 돌아오지 못한다. 그동안 혼자 맡은 매물은 안 보이고, 돌아오면 다시 보이며, 날수가 지나면 내려가고 되돌릴 수 없다. 사무소나 사업자에 이어 맡을 사람이 남은 매물은 그대로 보이고 그 사람이 맡는다.
    pub return_within_days: i64,
    /// 사업자나 중개사무소를 인증할 때 내는 서류. 누구에게나 같다.
    pub claim_papers: ClaimPapers,
}

/// 돌아오는 회원의 본인확인.
// No `Debug`: the token is good for one redemption.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Return {
    /// 본인인증 결과 토큰, `<handle>.<web_transaction_id>`.
    #[schema(min_length = 1)]
    pub identity_token: String,
}

/// The member a sign-in is of, one who left too.
#[derive(Clone, Copy, Debug, sqlx::FromRow)]
pub struct Known {
    /// Who.
    pub member_id: Uuid,
    /// Whether they may act.
    pub standing: Standing,
    /// When they left.
    pub left_at: Option<DateTime<Utc>>,
    /// They hold an identity verification, or a synthetic member's mark that stands in for it.
    pub verified: bool,
}

/// The member who signs in as `subject`.
///
/// # Errors
/// The store cannot be read.
pub async fn known(pool: &PgPool, subject: &str) -> sqlx::Result<Option<Known>> {
    sqlx::query_as(
        "SELECT member_id, standing, left_at, verified FROM member.signed_in WHERE zitadel_sub = $1",
    )
    .bind(subject)
    .fetch_optional(pool)
    .await
}

/// What whoever stands as `known` answers before anything else.
async fn ask_first(state: &AppState, known: Option<Known>) -> Answer<Option<AskFirst>> {
    let Some(known) = known else {
        return Ok(Some(AskFirst::SignUp));
    };
    Ok(match known.standing {
        Standing::Left => Some(AskFirst::ComeBack),
        Standing::Suspended => None,
        Standing::Unverified => Some(AskFirst::Identity),
        Standing::Acting => {
            let mut reads = state.pool.acquire().await?;
            let left =
                consent::unconsented(state, &mut reads, MEMBERSHIP, Some(known.member_id)).await?;
            (left == Some(true)).then_some(AskFirst::Consents)
        }
    })
}

/// 이 로그인이 회원인지, 정지되었는지, 탈퇴했는지. 웹이 로그인한 사람을 어느 화면으로 보낼지 여기서 안다.
#[utoipa::path(
    get,
    path = "/v1/me/standing",
    operation_id = "myStanding",
    responses((status = 200, description = "지금.", body = MyStanding))
)]
pub(crate) async fn standing(
    State(state): State<AppState>,
    caller: Caller<SignedIn>,
) -> Answer<Json<MyStanding>> {
    let known = synthetic::known(&state, &caller.subject).await?;
    let suspension = match &known {
        Some(known) if known.standing == Standing::Suspended => {
            let mut reads = state.pool.acquire().await?;
            suspension::now(&mut reads, known.member_id).await?
        }
        _ => None,
    };
    let days = TimeDelta::days(state.queries.after_leave_days);
    Ok(Json(MyStanding {
        state: match known.map(|known| known.standing) {
            None => SignInState::None,
            Some(Standing::Acting | Standing::Unverified) => SignInState::Member,
            Some(Standing::Suspended) => SignInState::Suspended,
            Some(Standing::Left) => SignInState::Left,
        },
        ask_first: ask_first(&state, known).await?,
        identity_verified: known.is_some_and(|known| known.verified),
        suspension,
        may_return_until: known
            .and_then(|known| known.left_at)
            .map(|left_at| left_at + days),
        return_within_days: state.queries.after_leave_days,
        claim_papers: ClaimPapers::asked(&state.queries.paper_upload),
    }))
}

/// 탈퇴한 회원이 본인확인을 하고 돌아온다. 동의·소속·매물·관심·알림은 떠날 때 그대로이고, 이미 지운 서류는 돌아오지 않는다. 정지는 그대로 이어진다.
#[utoipa::path(
    post,
    path = "/v1/me/return",
    operation_id = "comeBack",
    request_body = Return,
    responses(
        (status = 204, description = "다시 회원이다."),
        (status = 404, description = "code not_a_member: 이 로그인의 회원이 없다. 가입한다."),
        (status = 409, description = "code already_member: 탈퇴하지 않은 회원이다. code erasing: 지우기 시작해 돌아올 수 없다. 다 지운 뒤 새로 가입한다."),
        (status = 422, description = "code identity_refused: 본인인증 기관이 토큰을 받지 않았다. identity_mismatch: 떠난 회원과 다른 사람이거나, 떠난 회원에게 본인인증이 없었다."),
    )
)]
pub(crate) async fn come_back(
    State(state): State<AppState>,
    caller: Caller<SignedIn>,
    Json(Return { identity_token }): Json<Return>,
) -> Answer<StatusCode> {
    let member_id = match known(&state.pool, &caller.subject).await? {
        None => return Err(Reason::NotAMember.into()),
        Some(known) if known.standing == Standing::Left => known.member_id,
        Some(_) => return Err(Reason::AlreadyMember.into()),
    };
    let proven = identity::prove(&state, &caller.subject, &identity_token).await?;
    if !identity::is_of(&state.pool, member_id, &proven.ci_hmac).await? {
        return Err(Reason::IdentityMismatch.into());
    }
    if erasure::come_back(&state.pool, state.ledger.as_ref(), member_id)
        .await
        .map_err(service_shell::Problem::unavailable)?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Reason::Erasing.into())
    }
}
