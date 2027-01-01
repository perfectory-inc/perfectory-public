//! A person's account from outside a sign-in: they verify who they are, and the e-mail and password they sign in by are
//! theirs to set.
//!
//! One way for who joins, who forgot, and who changes them: the verification (`identity`) finds the member who holds its
//! CI, or makes one once the terms are agreed to, and a proof of it, good for ten minutes, sets both. No mail is sent.
//!
//! No one is signed in, so a verification and its proof are the browser's: the product's server gives each browser a
//! value only its cookie holds, and what one browser started no other finishes.

use std::{collections::HashSet, sync::LazyLock};

use anyhow::{anyhow, Context as _};
use aws_lc_rs::constant_time::verify_slices_are_equal;
use axum::{extract::State, http::StatusCode};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;
use foundation_shared_kernel::{ContactId, MemberId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use service_shell::{commit_so_far, Json, Problem};
use utoipa::ToSchema;

use crate::{
    audit, consent,
    contact::SealedContact,
    contract,
    email::{address, holder, taken},
    erasure,
    identity::{self, Proven},
    refusal::Reason,
    sign_in::{answered, ready, LONGEST_PASSWORD},
    vault::Vault,
    Answer, AppState, MemberKind, NewContact, NewMember, Proof,
};

/// The fewest characters of a password a member sets.
const SHORTEST_PASSWORD: usize = 8;

/// The 10,000 most used passwords that [`password_refused`] would else take, in lower case and the most used first: from
/// the NCSC's list of the 100,000 most used (`SecLists`, MIT).
static COMMON_PASSWORDS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    include_str!("account/common-passwords.txt")
        .lines()
        .collect()
});

/// Our own names, in lower case: the last is the Korean one typed on a keyboard left in English. Whoever guesses at this
/// service tries them first, and no list of the world's most used passwords has them.
const OUR_NAMES: [&str; 3] = ["gongzzang", "perfectory", "rhdwkd"];

/// How long a proof sets an e-mail and a password, in seconds.
const SETS_WITHIN_S: i64 = 10 * 60;

/// 로그인하지 않은 사람의 본인인증 시작.
// No `Debug`: the value is the browser's secret.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountIdentityStart {
    /// 부른 앱이 이 브라우저에만 준 값. 시작한 브라우저만 끝낼 수 있다.
    #[schema(min_length = 32, max_length = 200)]
    browser: String,
    /// 창이 끝나고 돌아갈 우리 앱의 화면.
    return_url: String,
}

/// 로그인하지 않은 사람의 본인인증 끝.
// No `Debug`: the values are secret.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountIdentityFinish {
    /// 시작할 때 낸 값.
    #[schema(min_length = 32, max_length = 200)]
    browser: String,
    /// `<handle>.<web_transaction_id>`.
    identity_token: String,
    /// 가입이면 동의한 지금의 판들(`membership` 의 필수 판 모두). 없으면 가입하지 않고 찾기만 한다.
    #[serde(default)]
    consents: Option<Vec<String>>,
}

/// 본인인증한 사람의 계정.
// No `Debug`: the values are personal and secret.
#[derive(Serialize, ToSchema)]
pub struct Account {
    /// 이 회원의 이메일. 아직 없으면 null.
    #[schema(required = true)]
    email: Option<String>,
    /// 이메일과 비밀번호를 정할 때 낸다. 10분 동안 쓴다.
    proof: String,
}

/// 로그인할 이메일과 비밀번호.
// No `Debug`: the values are personal and secret.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewSignIn {
    /// 본인인증을 시작할 때 낸 값.
    #[schema(min_length = 32, max_length = 200)]
    browser: String,
    /// 본인인증을 끝내고 받은 값.
    proof: String,
    /// 로그인할 이메일.
    #[schema(min_length = 3, max_length = 254)]
    email: String,
    /// 새 비밀번호.
    #[schema(min_length = 8, max_length = 200)]
    password: String,
}

/// 정한 이메일과 비밀번호의 주인.
#[derive(Serialize, ToSchema)]
pub struct SignInSet {
    /// 이 회원의 로그인(토큰의 `sub`). 부른 앱은 이 사람의 세션을 모두 끝낸다.
    sub: String,
    /// 이 회원의 브라우저라는 값. 로그인을 끝낼 때 받는 것과 같다.
    known_browser: String,
}

/// Whose verification a browser's is: no sign-in is named so, and none is a browser.
fn subject(browser: &str) -> String {
    format!("browser:{browser}")
}

/// That `browser` proved to be `member_id`, until `until` (epoch seconds): the two in the clear, and the vault's word.
async fn proof(
    vault: &dyn Vault,
    member_id: MemberId,
    until: i64,
    browser: &str,
) -> anyhow::Result<String> {
    let word = vault
        .proof(&format!("{member_id} {until} {browser}"))
        .await?;
    Ok(format!(
        "{member_id}.{until}.{}",
        URL_SAFE_NO_PAD.encode(word)
    ))
}

/// Who `browser` proved to be by `given`, while it stands.
async fn proven(vault: &dyn Vault, given: &str, browser: &str) -> anyhow::Result<Option<MemberId>> {
    let mut parts = given.splitn(3, '.');
    let member_id = parts.next().and_then(|id| id.parse().ok());
    let until = parts.next().and_then(|until| until.parse::<i64>().ok());
    let (Some(member_id), Some(until)) = (member_id, until) else {
        return Ok(None);
    };
    if until < Utc::now().timestamp() {
        return Ok(None);
    }
    let made = proof(vault, member_id, until, browser).await?;
    Ok(verify_slices_are_equal(made.as_bytes(), given.as_bytes())
        .is_ok()
        .then_some(member_id))
}

/// 로그인하지 않은 사람의 본인인증을 시작한다. 가입, 아이디 찾기, 비밀번호 다시 정하기가 같은 길이다.
#[utoipa::path(
    post,
    path = "/v1/sign-in/identity",
    operation_id = "startAccountIdentity",
    request_body = AccountIdentityStart,
    responses(
        (status = 201, description = "본인인증 창과 이 브라우저에 봉인된 handle.", body = contract::IdentityVerification),
        (status = 422, description = "code return_url_refused: 돌아갈 주소가 우리 앱(browser_origins)의 것이 아니다."),
        (status = 503, description = "본인인증 기관이 아직 설정되지 않았거나 닿지 않는다."),
    )
)]
pub async fn start(
    State(state): State<AppState>,
    Json(AccountIdentityStart {
        browser,
        return_url,
    }): Json<AccountIdentityStart>,
) -> Answer<(StatusCode, Json<Value>)> {
    identity::started(&state, &subject(&browser), &return_url).await
}

/// 본인인증을 끝내고 그 사람의 계정을 찾는다. `consents` 를 냈고 회원이 아니면 회원으로 만든다. 본인이니 이메일을 그대로 보여 준다.
#[utoipa::path(
    post,
    path = "/v1/sign-in/identity/finish",
    operation_id = "finishAccountIdentity",
    request_body = AccountIdentityFinish,
    responses(
        (status = 200, description = "이 사람의 이메일과, 이메일·비밀번호를 정할 수 있는 증거.", body = Account),
        (status = 403, description = "code consent_required: 가입의 필수 판 가운데 동의하지 않은 판이 있다. 본인인증을 쓰기 전에 거절한다."),
        (status = 404, description = "code not_a_member: 이 사람은 회원이 아니다. 가입한다."),
        (status = 409, description = "code erasing: 탈퇴한 뒤 지우는 중이다. 다 지운 뒤에 가입한다."),
        (status = 422, description = "code identity_refused: 본인인증 기관이 토큰을 받지 않았다. code consent_not_current: 지금의 판이 아닌 id 가 있다."),
        (status = 503, description = "본인인증 기관이나 로그인 디렉터리에 닿지 못했다. code consent_unpublished: 가입의 필수 종류에 지금의 판이 없다."),
    )
)]
pub async fn finish(
    State(state): State<AppState>,
    Json(AccountIdentityFinish {
        browser,
        identity_token,
        consents,
    }): Json<AccountIdentityFinish>,
) -> Answer<Json<Account>> {
    if let Some(consents) = &consents {
        consent::sign_up_consents(&state, consents).await?;
    }
    let proven = identity::prove(&state, &subject(&browser), &identity_token).await?;
    let member_id = match identity::holder(&state.pool, &proven.ci_hmac).await? {
        Some((member_id, _, left)) => {
            found(&state, member_id, left, consents.is_some(), &proven).await?;
            member_id
        }
        None => joined(&state, consents.ok_or(Reason::NotAMember)?, &proven).await?,
    };
    let vault = state.vault.as_ref();
    let until = Utc::now().timestamp() + SETS_WITHIN_S;
    let proof = proof(vault, member_id, until, &browser)
        .await
        .map_err(Problem::unavailable)?;
    let email = email_of(&state, member_id)
        .await
        .map_err(Problem::unavailable)?;
    Ok(Json(Account { email, proof }))
}

/// Keeps what the verification gave of the member who holds it. One who left is back when they are `joining`; who does
/// not join chooses that once signed in.
async fn found(
    state: &AppState,
    member_id: MemberId,
    left: bool,
    joining: bool,
    Proven { ci_hmac, person }: &Proven,
) -> Result<(), Problem> {
    if left {
        if !joining {
            return Ok(());
        }
        if !erasure::come_back(&state.pool, state.ledger.as_ref(), member_id)
            .await
            .map_err(Problem::unavailable)?
        {
            return Err(Reason::Erasing.into());
        }
    }
    identity::keep(
        &state.pool,
        state.vault.as_ref(),
        member_id,
        (ci_hmac, person),
    )
    .await
    .map(drop)
    .map_err(Problem::unavailable)
}

/// A new member who agreed to `consents`, with a sign-in no one enters by until they set a password.
async fn joined(
    state: &AppState,
    consents: Vec<String>,
    Proven { ci_hmac, person }: &Proven,
) -> Result<MemberId, Problem> {
    // A sign-up refused after this leaves a number no one signs in by.
    let sub = answered(ready(state)?.new_user().await.map(Ok))?;
    let new = NewMember {
        kind: MemberKind::Person,
        identity_token: String::new(),
        consents,
    };
    let member = state
        .queries
        .sign_up(
            &state.pool,
            state.vault.as_ref(),
            &sub,
            &new,
            Proof::Verified(ci_hmac, person),
        )
        .await?;
    member
        .as_ref()
        .and_then(|member| member["member_id"].as_str())
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| Problem::from(anyhow!("a new sign-in has no new member")))
}

/// The e-mail of `member_id`, none when they have none, audited as their own reading of it.
async fn email_of(state: &AppState, member_id: MemberId) -> anyhow::Result<Option<String>> {
    let held: Option<(ContactId, Vec<u8>)> = sqlx::query_as(
        "SELECT c.contact_id, c.email FROM member.member m \
         JOIN member.contact c ON c.contact_id = m.contact_id \
         WHERE m.member_id = $1 AND c.email IS NOT NULL",
    )
    .bind(member_id)
    .fetch_optional(&state.pool)
    .await?;
    let Some((contact_id, sealed)) = held else {
        return Ok(None);
    };
    let email = state
        .vault
        .open(member_id, "email", contact_id.as_uuid(), &sealed)
        .await?;
    let mut tx = state.pool.begin().await?;
    let member_id = member_id.to_string();
    audit(
        &mut tx,
        "member.read",
        &format!("member:{member_id}"),
        &member_id,
        &json!({ "attributes": ["email"] }),
    )
    .await?;
    commit_so_far(tx).await?;
    Ok(Some(email))
}

/// 본인인증한 사람이 로그인할 이메일과 비밀번호를 정한다. 앞의 비밀번호는 끝난다.
#[utoipa::path(
    post,
    path = "/v1/sign-in/password/new",
    operation_id = "setSignIn",
    request_body = NewSignIn,
    responses(
        (status = 200, description = "이 이메일과 비밀번호로 로그인할 수 있다. 앞의 세션은 부른 앱이 모두 끝낸다.", body = SignInSet),
        (status = 409, description = "code email_taken: 다른 회원의 이메일이다(같은 증거로 다시 낼 수 있다)."),
        (status = 422, description = "code identity_refused: 증거가 이 브라우저의 것이 아니거나 10분이 지났다. code email_invalid: 이메일의 모양이 아니다. code password_weak: 영문과 숫자를 섞은 8자 이상이 아니다. code password_common: 흔히 쓰이거나, 글자가 우리 서비스 이름뿐인 비밀번호다(둘 다 같은 증거로 다시 낼 수 있다)."),
    )
)]
pub async fn set(
    State(state): State<AppState>,
    Json(NewSignIn {
        browser,
        proof,
        email,
        password,
    }): Json<NewSignIn>,
) -> Answer<Json<SignInSet>> {
    let (sign_in, vault) = (ready(&state)?, state.vault.as_ref());
    let member_id = proven(vault, &proof, &browser)
        .await
        .map_err(Problem::unavailable)?
        .ok_or(Reason::IdentityRefused)?;
    let email = address(&email).ok_or(Reason::EmailInvalid)?;
    if let Some(refused) = password_refused(&password) {
        return Err(refused.into());
    }
    let (sub, contact_id): (String, Option<ContactId>) =
        sqlx::query_as("SELECT zitadel_sub, contact_id FROM member.member WHERE member_id = $1")
            .bind(member_id)
            .fetch_optional(&state.pool)
            .await?
            .ok_or(Reason::IdentityRefused)?;
    let looked_up = vault.lookup(email).await.map_err(Problem::unavailable)?;
    let unchanged = match holder(&state.pool, &looked_up).await? {
        Some((of, _)) if of != member_id => return Err(Reason::EmailTaken.into()),
        held => held.is_some(),
    };
    let contact = if unchanged {
        None
    } else {
        let contact_id = contact_id
            .context("a member with no contact")
            .map_err(Problem::unavailable)?;
        let theirs = NewContact {
            email: Some(email.to_owned()),
            ..NewContact::default()
        };
        Some(SealedContact::of(vault, member_id, contact_id, &theirs).await?)
    };
    // The e-mail stands first: after the password is another, nothing can be refused, and the app ends every session. Who
    // is cut off between the two sends both again.
    if let Some(contact) = contact {
        kept(&state, member_id, "email", Some(contact)).await?;
    }
    if !answered(sign_in.set_password(&sub, &password).await.map(Ok))? {
        return Err(Reason::PasswordWeak.into());
    }
    sqlx::query("UPDATE member.member SET password_set_at = now() WHERE member_id = $1")
        .bind(member_id)
        .execute(&state.pool)
        .await?;
    kept(&state, member_id, "password", None).await?;
    let known_browser = sign_in
        .known_browser(&sub)
        .await
        .map_err(Problem::unavailable)?;
    Ok(Json(SignInSet { sub, known_browser }))
}

/// Why a member may not set `password`: only what they set is asked this, never one they sign in by.
///
/// Zitadel asks the length and the number again (`member-login-policy.v1.json`); it cannot ask for a letter of either
/// case.
fn password_refused(password: &str) -> Option<Reason> {
    let has = |kind: fn(&char) -> bool| password.chars().any(|character| kind(&character));
    if password.chars().count() < SHORTEST_PASSWORD
        || password.len() > LONGEST_PASSWORD
        || !has(char::is_ascii_alphabetic)
        || !has(char::is_ascii_digit)
    {
        return Some(Reason::PasswordWeak);
    }
    let password = password.to_ascii_lowercase();
    // A name with numbers and marks around it is still only the name.
    let letters: String = password.chars().filter(|c| c.is_alphabetic()).collect();
    (COMMON_PASSWORDS.contains(password.as_str()) || OUR_NAMES.contains(&letters.as_str()))
        .then_some(Reason::PasswordCommon)
}

/// Audits that `member_id` set their `attribute`, with the `contact` it is in.
async fn kept(
    state: &AppState,
    member_id: MemberId,
    attribute: &str,
    contact: Option<SealedContact>,
) -> Result<(), Problem> {
    let mut tx = state.pool.begin().await?;
    if let Some(contact) = contact {
        contact.change(&mut tx).await.map_err(|error| {
            if taken(&error) {
                Problem::from(Reason::EmailTaken)
            } else {
                error.into()
            }
        })?;
    }
    let member_id = member_id.to_string();
    audit(
        &mut tx,
        "member.sign_in_set",
        &format!("member:{member_id}"),
        &member_id,
        &json!({ "attributes": [attribute] }),
    )
    .await?;
    commit_so_far(tx).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{password_refused, COMMON_PASSWORDS};
    use crate::refusal::Reason;

    #[test]
    fn a_password_is_eight_with_a_letter_and_a_number_and_none_of_the_most_used() {
        for taken in [
            "gongjang77",
            "GONGJANG77",
            "공장 a1공장공장",
            "gongjang77!",
            "my gongzzang 7",
        ] {
            assert!(password_refused(taken).is_none(), "{taken}");
        }
        let long = "a1".repeat(101);
        for weak in ["gong 77", "gongjang", "13579086", "공장공장공장77", &long] {
            assert!(
                matches!(password_refused(weak), Some(Reason::PasswordWeak)),
                "{weak}"
            );
        }
        for common in [
            "qwer1234",
            "a1234567",
            "Password1",
            "Gongzzang1!",
            "2027perfectory",
            "rhdWkd1234",
        ] {
            assert!(
                matches!(password_refused(common), Some(Reason::PasswordCommon)),
                "{common}"
            );
        }
        assert_eq!(COMMON_PASSWORDS.len(), 10_000);
    }
}
