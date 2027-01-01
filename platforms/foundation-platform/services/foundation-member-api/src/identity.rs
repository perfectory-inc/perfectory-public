//! A member's identity verification (본인인증).
//!
//! The service starts a verification for the signed-in caller and hands the web the agency's window and a handle; the
//! web hands back the handle with the id the window returned (`<handle>.<id>`, the requests' `identity_token`), and the
//! service redeems it with the agency, server to server, for the person, for that caller alone. One person is one member by their
//! CI's keyed hash (`Vault::identity`); everything the agency gave is kept sealed with the member's own key
//! (`member.identity_record`), and the name and phone it gave are their contact's. A person verifies once, as they join;
//! a claim compares the name written on it with that name ([`name_is`]). They verify again only when their name or phone
//! changed or no verification gave one. Someone not signed in verifies the same way, for their browser (`crate::account`).
//! The agency is NICE (`crate::nice`).

use anyhow::anyhow;
use async_trait::async_trait;
use axum::{extract::State, http::StatusCode};
use foundation_shared_kernel::{ContactId, MemberId};
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{commit, Caller, Joined, Json, Problem, SignedIn};

use crate::{
    contact::SealedContact, contract, refusal::Reason, vault::Vault, Answer, AppState, NewContact,
};

/// The person a verification names. No `Debug`: the values are personal.
pub struct VerifiedPerson {
    /// Which agency verified them.
    pub agency: &'static str,
    /// The CI (연계정보) the agency returned.
    pub ci: String,
    /// The real name the agency returned.
    pub name: String,
    /// The phone verified with, when the agency returned one.
    pub phone: Option<String>,
    /// Everything the agency returned of them, as it wrote it.
    pub given: String,
}

impl VerifiedPerson {
    /// What their contact takes of it. The e-mail is never a verification's.
    pub(crate) fn contact(&self) -> NewContact {
        NewContact {
            name: Some(self.name.clone()),
            email: None,
            phone: self.phone.clone(),
        }
    }
}

/// Everything one verification gave of a member, sealed with their key: a row of `member.identity_record`.
pub(crate) struct SealedRecord {
    record_id: uuid::Uuid,
    member_id: MemberId,
    agency: &'static str,
    given: Vec<u8>,
}

impl SealedRecord {
    /// `given`, what `agency` returned of `member_id`, sealed.
    ///
    /// # Errors
    /// The vault cannot seal it.
    pub(crate) async fn of(
        vault: &dyn Vault,
        member_id: MemberId,
        agency: &'static str,
        given: &str,
    ) -> anyhow::Result<Self> {
        let record_id = uuid::Uuid::now_v7();
        let given = vault.seal(member_id, "given", record_id, given).await?;
        Ok(Self {
            record_id,
            member_id,
            agency,
            given,
        })
    }

    /// Adds it, once the member's verification is there.
    ///
    /// # Errors
    /// The store refuses it.
    pub(crate) async fn append(self, tx: &mut sqlx::PgConnection) -> sqlx::Result<()> {
        sqlx::query(
            "INSERT INTO member.identity_record (record_id, member_id, agency, given) VALUES ($1, $2, $3, $4)",
        )
        .bind(self.record_id)
        .bind(self.member_id)
        .bind(self.agency)
        .bind(self.given)
        .execute(tx)
        .await
        .map(|_| ())
    }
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
    path = "/v1/me/identity-verifications",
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
    started(&state, &caller.subject, &body.return_url).await
}

/// A verification started for `subject`, back to `return_url`: the window and the handle, as a route answers them.
///
/// # Errors
/// No agency is set up or it could not be asked, or `return_url` is not our apps'.
pub(crate) async fn started(
    state: &AppState,
    subject: &str,
    return_url: &str,
) -> Answer<(StatusCode, Json<Value>)> {
    let started = agency(state)?
        .start(subject, return_url)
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

/// A person proven: the HMAC of their CI, and what the agency gave of them.
pub(crate) struct Proven {
    pub(crate) ci_hmac: Vec<u8>,
    pub(crate) person: VerifiedPerson,
}

/// Redeems `token`, the verification `subject` started.
///
/// # Errors
/// The agency refused the token, or it or the vault could not be asked.
pub(crate) async fn prove(state: &AppState, subject: &str, token: &str) -> Result<Proven, Problem> {
    let agency = agency(state)?;
    // The agency says who a token names once. What keeps its answer is asked first: found out after, the person would
    // have to verify again.
    drop(state.pool.acquire().await?);
    state.vault.ready().await.map_err(Problem::unavailable)?;
    let person = agency
        .verify(subject, token)
        .await
        .map_err(|error| match error {
            IdentityError::Refused => Reason::IdentityRefused.into(),
            unavailable @ IdentityError::Unavailable(_) => Problem::unavailable(unavailable),
        })?;
    let ci_hmac = state
        .vault
        .identity(&person.ci)
        .await
        .map_err(Problem::unavailable)?;
    Ok(Proven { ci_hmac, person })
}

/// Whether `ci_hmac` is of the person who is `member_id`.
///
/// # Errors
/// The store cannot be read.
pub(crate) async fn is_of(
    pool: &sqlx::PgPool,
    member_id: MemberId,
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

/// Who holds the verification whose CI's HMAC is `ci_hmac`: the member, their sign-in, and whether they left.
///
/// # Errors
/// The store cannot be read.
pub(crate) async fn holder(
    pool: &sqlx::PgPool,
    ci_hmac: &[u8],
) -> sqlx::Result<Option<(MemberId, String, bool)>> {
    sqlx::query_as(
        "SELECT m.member_id, m.zitadel_sub, m.left_at IS NOT NULL FROM member.identity_verification v \
         JOIN member.member m USING (member_id) WHERE v.ci_hmac = $1 AND m.version IS NOT NULL",
    )
    .bind(ci_hmac)
    .fetch_optional(pool)
    .await
}

/// `text` without its spaces, as names are compared.
pub(crate) fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// What a name written on a claim is to the member who makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NameIs {
    /// The one their verification gave; any at all for the owner's temporary member, whose mark stands in for it.
    Theirs,
    /// Another than the one their verification gave.
    Another,
    /// No verification of theirs gave a name.
    Unknown,
}

/// The name `member_id`'s verification gave, their contact's; none when none gave one.
///
/// # Errors
/// The store cannot be read, or the name does not open.
pub(crate) async fn verified_name(
    pool: &sqlx::PgPool,
    vault: &dyn Vault,
    member_id: MemberId,
) -> anyhow::Result<Option<String>> {
    let held: Option<(ContactId, Vec<u8>)> = sqlx::query_as(
        "SELECT c.contact_id, c.name FROM member.member m JOIN member.contact c ON c.contact_id = m.contact_id \
         WHERE m.member_id = $1 AND c.name IS NOT NULL \
           AND EXISTS (SELECT FROM member.identity_verification v WHERE v.member_id = m.member_id) \
           AND EXISTS (SELECT FROM member.identity_record r WHERE r.member_id = m.member_id)",
    )
    .bind(member_id)
    .fetch_optional(pool)
    .await?;
    Ok(match held {
        None => None,
        Some((contact_id, sealed)) => Some(
            vault
                .open(member_id, "name", contact_id.as_uuid(), &sealed)
                .await?,
        ),
    })
}

/// Whether `member_id` is the owner's temporary member, whose mark stands in for a verification.
///
/// # Errors
/// The store cannot be read.
pub(crate) async fn temporary(pool: &sqlx::PgPool, member_id: MemberId) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.synthetic_member WHERE member_id = $1 AND kind = 'temporary')",
    )
    .bind(member_id)
    .fetch_one(pool)
    .await
}

/// What the name `written` is to `member_id`. The mark of a `load` member stands in for nothing here: only the owner's
/// `temporary` one claims without a verification.
///
/// # Errors
/// The store cannot be read, or their name does not open.
pub(crate) async fn name_is(
    pool: &sqlx::PgPool,
    vault: &dyn Vault,
    member_id: MemberId,
    written: &str,
) -> anyhow::Result<NameIs> {
    if temporary(pool, member_id).await? {
        return Ok(NameIs::Theirs);
    }
    Ok(match verified_name(pool, vault, member_id).await? {
        None => NameIs::Unknown,
        Some(name) if compact(&name) == compact(written) => NameIs::Theirs,
        Some(_) => NameIs::Another,
    })
}

/// A member's verification to record (contract `IdentityRecord`): the first of one imported from the old Gongzzang
/// without a CI, or another of one whose name or phone changed.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityRecord {
    /// The verification's result token, `<handle>.<id>`.
    pub identity_token: String,
}

/// What recording a member's verification came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Recorded {
    /// The member holds the verification now, or held this person's already: its name and phone are theirs from now on.
    Verified,
    /// The member holds another person's verification.
    Mismatch,
    /// Another member holds it: this sign-in's logins are theirs now and this member left, a duplicate of them.
    Linked,
    /// The member who holds it left and the erasure run has not taken it yet: once their days are over.
    Leaving,
}

/// Records the verification of `person`, their CI's HMAC `ci_hmac`, for `member_id`, who signs in as `zitadel_sub`.
///
/// One person is one member: when another member holds it, this sign-in's logins move to them and this member leaves
/// (the erasure ledger first, as a leaving does).
///
/// # Errors
/// The store, the vault, the directory or the erasure ledger fails.
pub async fn record(
    pool: &sqlx::PgPool,
    vault: &dyn Vault,
    (logins, ledger): (&dyn crate::link::Logins, &dyn crate::erasure::ErasureLedger),
    member_id: MemberId,
    zitadel_sub: &str,
    (ci_hmac, person): (&[u8], &VerifiedPerson),
) -> anyhow::Result<Recorded> {
    let own: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT ci_hmac FROM member.identity_verification WHERE member_id = $1")
            .bind(member_id)
            .fetch_optional(pool)
            .await?;
    if let Some(own) = own {
        if own != ci_hmac {
            return Ok(Recorded::Mismatch);
        }
        return keep(pool, vault, member_id, (ci_hmac, person)).await;
    }
    match holder(pool, ci_hmac).await? {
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
            commit(tx).await?;
            Ok(Recorded::Linked)
        }
        None => keep(pool, vault, member_id, (ci_hmac, person)).await,
    }
}

/// Keeps what a verification gave of `member_id`: the verification itself when it is their first, all of it sealed, and
/// its name and phone as their contact's. Nothing is kept of another person than their first verification's
/// ([`Recorded::Mismatch`]).
///
/// # Errors
/// The store or the vault fails, or another member holds the verification.
pub(crate) async fn keep(
    pool: &sqlx::PgPool,
    vault: &dyn Vault,
    member_id: MemberId,
    (ci_hmac, person): (&[u8], &VerifiedPerson),
) -> anyhow::Result<Recorded> {
    let contact_id: ContactId =
        sqlx::query_scalar("SELECT contact_id FROM member.member WHERE member_id = $1")
            .bind(member_id)
            .fetch_one(pool)
            .await?;
    // Sealed before a connection is taken: each asks the vault.
    let contact = SealedContact::of(vault, member_id, contact_id, &person.contact()).await?;
    let given = SealedRecord::of(vault, member_id, person.agency, &person.given).await?;
    let mut tx = pool.begin().await?;
    let first = sqlx::query(
        "INSERT INTO member.identity_verification (member_id, ci_hmac, verified_at) VALUES ($1, $2, now()) \
         ON CONFLICT (member_id) DO NOTHING",
    )
    .bind(member_id)
    .bind(ci_hmac)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if first {
        crate::suspension::carry(&mut tx, member_id, ci_hmac).await?;
    } else {
        // Asked again here: two verifications of one member at one moment both found none before.
        let theirs: bool = sqlx::query_scalar(
            "SELECT ci_hmac = $2 FROM member.identity_verification WHERE member_id = $1",
        )
        .bind(member_id)
        .bind(ci_hmac)
        .fetch_one(&mut *tx)
        .await?;
        if !theirs {
            return Ok(Recorded::Mismatch);
        }
    }
    given.append(&mut tx).await?;
    contact.change(&mut tx).await?;
    let member_id = member_id.to_string();
    crate::audit(
        &mut tx,
        "member.verify",
        &format!("member:{member_id}"),
        &member_id,
        &json!({ "identity": if first { "recorded" } else { "recorded_again" } }),
    )
    .await?;
    commit(tx).await?;
    Ok(Recorded::Verified)
}

/// 본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)이 한 번 본인인증하거나, 이름이나 휴대폰 번호를 바꿨거나 본인인증한 이름이 없는 회원이 다시 한다(그 이름과 번호가 이제 이 회원의 것이다). 한 사람은 한 회원: 다른 회원이 그 본인인증을 가졌으면 이 로그인 수단을 그 회원에 붙이고 이 회원은 탈퇴한다(중복).
#[utoipa::path(
    post,
    path = "/v1/me/identity",
    operation_id = "recordIdentityVerification",
    request_body = contract::IdentityRecord,
    responses(
        (status = 204, description = "이 회원이 그 본인인증을 가졌다(이미 같은 사람의 것을 가졌으면 이름과 휴대폰 번호가 새것이 된다)."),
        (status = 409, description = "code linked: 다른 회원이 이 본인인증을 가져 이 로그인 수단을 그 회원에 붙였고 이 회원은 탈퇴했다(다시 로그인하면 그 회원). code other_left: 그 회원이 탈퇴해 지우기를 기다리는 중(그 로그인으로 돌아오거나, 지운 뒤에 된다)."),
        (status = 422, description = "code identity_refused: 본인인증 기관이 토큰을 받지 않았다. identity_mismatch: 이 회원은 다른 사람의 본인인증을 가졌다."),
    )
)]
pub(crate) async fn record_verification(
    State(state): State<AppState>,
    caller: Caller<Joined>,
    Json(body): Json<IdentityRecord>,
) -> Answer<StatusCode> {
    let logins = state.directory()?;
    let proven = prove(&state, &caller.subject, &body.identity_token).await?;
    let recorded = record(
        &state.pool,
        state.vault.as_ref(),
        (logins, state.ledger.as_ref()),
        caller.member_id,
        &caller.subject,
        (&proven.ci_hmac, &proven.person),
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
