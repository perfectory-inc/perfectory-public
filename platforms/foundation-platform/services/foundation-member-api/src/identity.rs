//! A member's identity verification (본인인증).
//!
//! The service starts a verification for the signed-in caller and hands the web the agency's window and a handle; the
//! web hands back the handle with the id the window returned (`<handle>.<id>`, the requests' `identity_token`), and the
//! service redeems it with the agency, server to server, for the person's CI and name, for that caller alone. Neither is
//! kept: each becomes a keyed hash (`Vault::identity`). A person verifies once, as they join; a claim compares the name
//! written on it with that hash ([`name_is`]). They verify again only when their name changed or none was kept. The agency
//! is NICE (`crate::nice`).

use anyhow::anyhow;
use async_trait::async_trait;
use axum::{extract::State, http::StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{Caller, Json, Member, Problem, SignedIn};

use crate::{contract, refusal::Reason, vault::Vault, Answer, AppState};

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
    /// The agency refused the token: forged, used or expired. It counts against the member's day.
    Refused,
    /// The agency could not be asked, or answered what says nothing of the person: its trouble or our set-up's, never
    /// the member's. It is answered 503, which one line of the log at ERROR says with its cause.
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

/// 본인인증 시작: 본인인증 기관(NICE)의 창 주소와 이 로그인에 봉인된 handle 을 준다. 창이 돌려준 `web_transaction_id` 를 붙인 `<handle>.<web_transaction_id>` 가 가입과 본인인증 다시 하기의 `identity_token` 이다(10분 안, 한 번).
#[utoipa::path(
    post,
    path = "/v1/members/me/identity-verifications",
    operation_id = "startIdentityVerification",
    request_body = contract::IdentityVerificationStart,
    responses(
        (status = 201, description = "본인인증 창과 handle.", body = contract::IdentityVerification),
        (status = 422, description = "code return_url_refused: 돌아갈 주소가 우리 앱(browser_origins)의 것이 아니다."),
    )
)]
pub(crate) async fn start(
    State(state): State<AppState>,
    caller: Caller<SignedIn>,
    Json(body): Json<IdentityVerificationStart>,
) -> Answer<(StatusCode, Json<Value>)> {
    let started = agency(&state)?
        .start(&caller.subject, &body.return_url)
        .await
        .map_err(|error| match error {
            IdentityError::Refused => Reason::ReturnUrlRefused.into(),
            unavailable @ IdentityError::Unavailable(_) => Problem::unavailable(unavailable),
        })?;
    let answer = json!({ "auth_url": started.auth_url, "handle": started.handle });
    Ok((StatusCode::CREATED, Json(answer)))
}

/// The verification agency, once it is set up.
fn agency(state: &AppState) -> Result<&dyn IdentityVerifier, Problem> {
    state
        .identity
        .as_deref()
        .ok_or_else(|| Problem::unavailable(anyhow!("no identity verification agency is set up")))
}

/// What the store keeps of a person: the HMAC of their CI and the keyed hash of their name.
pub(crate) struct Proven {
    pub(crate) ci_hmac: Vec<u8>,
    pub(crate) name_hash: Vec<u8>,
}

/// Redeems `token`, the verification `subject` started; the person themselves is not kept.
///
/// # Errors
/// The agency refused the token, or it or the vault could not be asked.
pub(crate) async fn prove(state: &AppState, subject: &str, token: &str) -> Result<Proven, Problem> {
    let person = agency(state)?
        .verify(subject, token)
        .await
        .map_err(|error| match error {
            IdentityError::Refused => Reason::IdentityRefused.into(),
            unavailable @ IdentityError::Unavailable(_) => Problem::unavailable(unavailable),
        })?;
    let vault = state.vault.as_ref();
    let ci_hmac = vault
        .identity(&person.ci)
        .await
        .map_err(Problem::unavailable)?;
    let name_hash = name_hash(vault, &person.name)
        .await
        .map_err(Problem::unavailable)?;
    Ok(Proven { ci_hmac, name_hash })
}

/// Whether `ci_hmac` is of the person who is `member_id`.
///
/// # Errors
/// The store cannot be read.
pub(crate) async fn is_of(
    pool: &sqlx::PgPool,
    member_id: uuid::Uuid,
    ci_hmac: &[u8],
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.identity_verification WHERE member_id = $1 AND ci_hmac = $2)",
    )
    .bind(member_id)
    .bind(ci_hmac)
    .fetch_one(pool)
    .await
}

/// `text` without its spaces, as names are compared.
pub(crate) fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// What a name is compared as: its keyed hash, spaces removed, under the CI's key (a CI never starts `name:`).
///
/// # Errors
/// The vault cannot make it.
pub async fn name_hash(vault: &dyn Vault, name: &str) -> anyhow::Result<Vec<u8>> {
    vault.identity(&format!("name:{}", compact(name))).await
}

/// What a name written on a claim is to the member who makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NameIs {
    /// The one their verification gave; any at all for the owner's temporary member, whose mark stands in for it.
    Theirs,
    /// Another than the one their verification gave.
    Another,
    /// Their verification kept no name.
    Unknown,
    /// They have no verification.
    Unverified,
}

/// The hash of the name the newest verification of `v`, a row of `member.identity_verification`, gave; null when none.
pub(crate) const NAME_HASH: &str = "coalesce((SELECT n.name_hash FROM member.verified_name n \
     WHERE n.member_id = v.member_id ORDER BY n.recorded_at DESC LIMIT 1), v.name_hash)";

/// What the name whose keyed hash is `written` is to `member_id`. The mark of a `load` member stands in for nothing
/// here: only the owner's `temporary` one claims without a verification.
///
/// # Errors
/// The store cannot be read.
pub(crate) async fn name_is(
    pool: &sqlx::PgPool,
    member_id: uuid::Uuid,
    written: &[u8],
) -> sqlx::Result<NameIs> {
    let temporary: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.synthetic_member WHERE member_id = $1 AND kind = 'temporary')",
    )
    .bind(member_id)
    .fetch_one(pool)
    .await?;
    if temporary {
        return Ok(NameIs::Theirs);
    }
    let held: Option<Option<Vec<u8>>> = sqlx::query_scalar(&format!(
        "SELECT {NAME_HASH} FROM member.identity_verification v WHERE v.member_id = $1"
    ))
    .bind(member_id)
    .fetch_optional(pool)
    .await?;
    Ok(match held {
        None => NameIs::Unverified,
        Some(None) => NameIs::Unknown,
        Some(Some(name)) if name == written => NameIs::Theirs,
        Some(Some(_)) => NameIs::Another,
    })
}

/// A member's verification to record (contract `IdentityRecord`): the first of one imported from the old Gongzzang
/// without a CI, or another of one whose name changed or was not kept.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityRecord {
    /// The verification's result token, `<handle>.<id>`.
    pub identity_token: String,
}

/// What recording a member's verification came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Recorded {
    /// The member holds the verification now, or held this person's already: its name is theirs from now on.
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
    let own: Option<(Vec<u8>, Option<Vec<u8>>)> = sqlx::query_as(&format!(
        "SELECT v.ci_hmac, {NAME_HASH} FROM member.identity_verification v WHERE v.member_id = $1"
    ))
    .bind(member_id)
    .fetch_optional(pool)
    .await?;
    if let Some((own, name)) = own {
        if own != ci_hmac {
            return Ok(Recorded::Mismatch);
        }
        if name.as_deref() != Some(name_hash) {
            let mut tx = pool.begin().await?;
            sqlx::query("INSERT INTO member.verified_name (member_id, name_hash) VALUES ($1, $2)")
                .bind(member_id)
                .bind(name_hash)
                .execute(&mut *tx)
                .await?;
            let member_id = member_id.to_string();
            crate::audit(
                &mut tx,
                "member.verify",
                &format!("member:{member_id}"),
                &member_id,
                &json!({ "identity": "name_recorded" }),
            )
            .await?;
            tx.commit().await?;
        }
        return Ok(Recorded::Verified);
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
            crate::erasure::left(pool, ledger, member_id).await?;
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
            crate::suspension::carry(&mut tx, member_id, ci_hmac).await?;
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

/// 본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)이 한 번 본인인증하거나, 이름을 바꿨거나 이름이 남아 있지 않은 회원이 다시 한다(그 이름이 이제 이 회원의 이름이다). 한 사람은 한 회원: 다른 회원이 그 본인인증을 가졌으면 이 로그인 수단을 그 회원에 붙이고 이 회원은 탈퇴한다(중복).
#[utoipa::path(
    post,
    path = "/v1/members/me/identity",
    operation_id = "recordIdentityVerification",
    request_body = contract::IdentityRecord,
    responses(
        (status = 204, description = "이 회원이 그 본인인증을 가졌다(이미 같은 사람의 것을 가졌으면 이름만 새로 남는다)."),
        (status = 409, description = "code linked: 다른 회원이 이 본인인증을 가져 이 로그인 수단을 그 회원에 붙였고 이 회원은 탈퇴했다(다시 로그인하면 그 회원). code other_left: 그 회원이 탈퇴해 지우기를 기다리는 중(그 로그인으로 돌아오거나, 지운 뒤에 된다)."),
        (status = 422, description = "code identity_refused: 본인인증 기관이 토큰을 받지 않았다. identity_mismatch: 이 회원은 다른 사람의 본인인증을 가졌다."),
    )
)]
pub(crate) async fn record_verification(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Json(body): Json<IdentityRecord>,
) -> Answer<StatusCode> {
    let logins = state.directory()?;
    let proven = prove(&state, &caller.subject, &body.identity_token).await?;
    let recorded = record(
        &state.pool,
        logins,
        state.ledger.as_ref(),
        caller.member_id,
        &caller.subject,
        (&proven.ci_hmac, &proven.name_hash),
    )
    .await
    .map_err(Problem::unavailable)?;
    match recorded {
        Recorded::Verified => Ok(StatusCode::NO_CONTENT),
        Recorded::Mismatch => Err(Reason::IdentityMismatch.into()),
        Recorded::Linked => Err(Reason::Linked.into()),
        Recorded::Leaving => Err(Reason::OtherLeft.into()),
    }
}
