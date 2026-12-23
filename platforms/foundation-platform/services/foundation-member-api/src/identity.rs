//! A member's identity verification (본인인증).
//!
//! The service starts a verification for the signed-in caller and hands the web the agency's window and a handle; the
//! web hands back the handle with the id the window returned (`<handle>.<id>`, the requests' `identity_token`), and the
//! service redeems it with the agency, server to server, for the person's CI and name, for that caller alone. Neither is kept: the CI becomes its HMAC (`Vault::identity`) and the name is only
//! compared. The agency is NICE (`crate::nice`).

use async_trait::async_trait;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;

use crate::AppState;

/// The person a verification names. No `Debug`: both values are personal and stay in memory.
pub struct VerifiedPerson {
    /// The CI (연계정보) the agency returned.
    pub ci: String,
    /// The real name the agency returned.
    pub name: String,
}

/// Why a verification token gave no person.
#[derive(Debug)]
pub enum IdentityError {
    /// The agency refused the token: forged, used or expired.
    Refused,
    /// The agency could not be asked.
    Unavailable(String),
}

impl std::fmt::Display for IdentityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused => write!(f, "the identity verification token was refused"),
            Self::Unavailable(why) => write!(
                f,
                "the identity verification agency could not be asked: {why}"
            ),
        }
    }
}

impl std::error::Error for IdentityError {}

/// A started verification: the agency's window, and the handle the result token is sent back with.
pub struct Started {
    /// The agency's window the browser opens.
    pub auth_url: String,
    /// Sealed to the caller and the window: sent back as the result token's first part.
    pub handle: String,
}

/// Starts verifications and redeems their result tokens.
#[async_trait]
pub trait IdentityVerifier: Send + Sync {
    /// The agency's window where `subject` verifies, which sends the person back to `return_url` with the window's id.
    ///
    /// # Errors
    /// `return_url` is not one of our apps' (refused), or the agency could not be asked.
    async fn start(&self, subject: &str, return_url: &str) -> Result<Started, IdentityError>;

    /// The person `token` names, when `subject` started the verification it finishes.
    ///
    /// # Errors
    /// The agency refused the token, `subject` started no verification it finishes, or the agency could not be asked.
    async fn verify(&self, subject: &str, token: &str) -> Result<VerifiedPerson, IdentityError>;
}

/// Where a started verification sends the person back (contract `IdentityVerificationStart`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityVerificationStart {
    /// The page of ours the window sends the person back to.
    pub return_url: String,
}

/// `POST /v1/members/me/identity-verifications`: the agency's window for the signed-in caller (`201 {auth_url, handle}`),
/// `422` for a return URL outside our apps, `503` with no agency configured or reachable.
pub async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<IdentityVerificationStart>,
) -> Response {
    let subject = match crate::subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    let Some(identity) = state.identity.as_deref() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match identity.start(&subject, &body.return_url).await {
        Ok(started) => (
            StatusCode::CREATED,
            Json(json!({ "auth_url": started.auth_url, "handle": started.handle })),
        )
            .into_response(),
        Err(IdentityError::Refused) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "result": "return_url_refused" })),
        )
            .into_response(),
        Err(IdentityError::Unavailable(why)) => {
            tracing::warn!(why, "the identity verification agency could not be asked");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// A verification a member who has none records (contract `IdentityRecord`): a member imported from the old
/// Gongzzang without a CI verifies once at their next sign-in.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityRecord {
    /// The verification's result token, `<handle>.<id>`.
    pub identity_token: String,
}

/// What recording a member's verification came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Recorded {
    /// The member holds the verification now, or held this one already.
    Verified,
    /// The member holds another person's verification.
    Mismatch,
    /// Another member holds it: this sign-in's logins are theirs now and this member left, a duplicate of them.
    Linked,
    /// The member who holds it left and the erasure run has not taken it yet: once their days are over.
    Leaving,
}

/// Records `ci_hmac` for `member_id`, who signs in as `zitadel_sub`.
///
/// One person is one member: when another member holds it, this sign-in's logins move to them and this member leaves
/// (the erasure ledger first, as a leaving does).
///
/// # Errors
/// The store, the directory or the erasure ledger fails.
pub async fn record(
    pool: &sqlx::PgPool,
    logins: &dyn crate::link::Logins,
    ledger: &dyn crate::erasure::ErasureLedger,
    member_id: uuid::Uuid,
    zitadel_sub: &str,
    (ci_hmac, name_hash): (&[u8], &[u8]),
) -> anyhow::Result<Recorded> {
    let own: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT ci_hmac FROM member.identity_verification WHERE member_id = $1")
            .bind(member_id)
            .fetch_optional(pool)
            .await?;
    if let Some(own) = own {
        return Ok(if own == ci_hmac {
            Recorded::Verified
        } else {
            Recorded::Mismatch
        });
    }
    let holder: Option<(uuid::Uuid, String, bool)> = sqlx::query_as(
        "SELECT m.member_id, m.zitadel_sub, c.left_at IS NOT NULL FROM member.identity_verification v \
         JOIN member.member m ON m.member_id = v.member_id \
         JOIN member.member_current c ON c.member_id = v.member_id WHERE v.ci_hmac = $1",
    )
    .bind(ci_hmac)
    .fetch_optional(pool)
    .await?;
    match holder {
        Some((_, _, true)) => Ok(Recorded::Leaving),
        Some((holder_id, holder_sub, false)) => {
            logins.move_to(zitadel_sub, &holder_sub).await?;
            ledger.request(member_id).await?;
            crate::erasure::left(pool, member_id).await?;
            let mut tx = pool.begin().await?;
            let holder_id = holder_id.to_string();
            crate::audit(
                &mut tx,
                "member.link",
                &format!("member:{holder_id}"),
                &holder_id,
                &json!({ "logins": "moved", "duplicate": member_id }),
            )
            .await?;
            tx.commit().await?;
            Ok(Recorded::Linked)
        }
        None => {
            let mut tx = pool.begin().await?;
            sqlx::query(
                "INSERT INTO member.identity_verification (member_id, ci_hmac, name_hash, verified_at) \
                 VALUES ($1, $2, $3, now())",
            )
            .bind(member_id)
            .bind(ci_hmac)
            .bind(name_hash)
            .execute(&mut *tx)
            .await?;
            let member_id = member_id.to_string();
            crate::audit(
                &mut tx,
                "member.verify",
                &format!("member:{member_id}"),
                &member_id,
                &json!({ "identity": "recorded" }),
            )
            .await?;
            tx.commit().await?;
            Ok(Recorded::Verified)
        }
    }
}

/// `POST /v1/members/me/identity`: the signed-in member records their verification (`204`).
///
/// `409` `{"result":"linked"}` when another member holds it (this sign-in's logins are theirs now, sign in again) or
/// `{"result":"leaving"}`, `422` `{"result":"identity_refused"}` or `{"result":"identity_mismatch"}`, `404` for no
/// member, `503` with no agency.
pub async fn record_verification(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<IdentityRecord>,
) -> Response {
    let subject = match crate::subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    let member_id = match state.queries.member_id(&state.pool, &subject).await {
        Ok(Some(member_id)) => member_id,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the member store failed a member id"
            );
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let (Some(verifier), Some(logins)) = (state.identity.as_deref(), state.logins.as_deref())
    else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let refused = |result: &str| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "result": result })),
        )
            .into_response()
    };
    let person = match verifier.verify(&subject, &body.identity_token).await {
        Ok(person) => person,
        Err(IdentityError::Refused) => return refused("identity_refused"),
        Err(IdentityError::Unavailable(why)) => {
            tracing::warn!(why, "the identity verification agency could not be asked");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let ci_hmac = match state.vault.identity(&person.ci).await {
        Ok(ci_hmac) => ci_hmac,
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the vault could not keep a CI"
            );
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let Ok(name_hash) = crate::title_deed::name_hash(state.vault.as_ref(), &person.name).await
    else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    drop(person);
    let held =
        |result: &str| (StatusCode::CONFLICT, Json(json!({ "result": result }))).into_response();
    match record(
        &state.pool,
        logins,
        state.ledger.as_ref(),
        member_id,
        &subject,
        (&ci_hmac, &name_hash),
    )
    .await
    {
        Ok(Recorded::Verified) => StatusCode::NO_CONTENT.into_response(),
        Ok(Recorded::Mismatch) => refused("identity_mismatch"),
        Ok(Recorded::Linked) => held("linked"),
        Ok(Recorded::Leaving) => held("leaving"),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "a member's verification could not be recorded"
            );
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// The `OpenAPI` path of starting a verification.
#[must_use]
pub fn openapi_paths() -> serde_json::Map<String, serde_json::Value> {
    let serde_json::Value::Object(paths) = json!({
        "/v1/members/me/identity-verifications": {
            "post": {
                "operationId": "startIdentityVerification",
                "summary": "본인인증 시작: 본인인증 기관(NICE)의 창 주소와 이 로그인에 봉인된 handle 을 준다. 창이 돌려준 web_transaction_id 를 붙인 \"<handle>.<web_transaction_id>\" 가 가입·사업자·사무소 청구의 identity_token 이다(10분 안, 한 번).",
                "security": [{ "memberToken": [] }],
                "requestBody": crate::body("IdentityVerificationStart"),
                "responses": {
                    "201": crate::answer("본인인증 창과 handle.", "IdentityVerification"),
                    "401": crate::inbox::unsigned(),
                    "422": { "description": "result return_url_refused: 돌아갈 주소가 우리 앱(browser_origins)의 것이 아니다." },
                    "503": { "description": "로그인 토큰의 서명 키를 읽지 못했거나, 본인인증 기관이 아직 설정되지 않았거나(계약 전 값 없음) 닿지 못했다." }
                }
            }
        },
        "/v1/members/me/identity": {
            "post": {
                "operationId": "recordIdentityVerification",
                "summary": "본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)이 한 번 본인인증한다. 한 사람은 한 회원: 다른 회원이 그 본인인증을 가졌으면 이 로그인 수단을 그 회원에 붙이고 이 회원은 탈퇴한다(중복).",
                "security": [{ "memberToken": [] }],
                "requestBody": crate::body("IdentityRecord"),
                "responses": {
                    "204": { "description": "이 회원이 그 본인인증을 가졌다(이미 같은 것을 가졌어도)." },
                    "401": crate::inbox::unsigned(),
                    "404": { "description": "이 로그인의 회원이 없다(탈퇴·정지도 같다)." },
                    "409": { "description": "result linked: 다른 회원이 이 본인인증을 가져 이 로그인 수단을 그 회원에 붙였고 이 회원은 탈퇴했다(다시 로그인하면 그 회원). result leaving: 그 회원이 탈퇴해 지우기를 기다리는 중(정해 둔 기간이 지나 지운 뒤에 된다)." },
                    "422": { "description": "result identity_refused: 본인인증 기관이 토큰을 받지 않았다. identity_mismatch: 이 회원은 다른 사람의 본인인증을 가졌다." },
                    "503": { "description": "로그인 토큰의 서명 키, 본인인증 기관(계약 전 값 없음)이나 로그인 디렉터리, 삭제 원장에 닿지 못했다." }
                }
            }
        }
    }) else {
        unreachable!("a JSON object literal")
    };
    paths
}
