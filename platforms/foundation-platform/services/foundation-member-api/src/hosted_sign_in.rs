//! What is typed on Zitadel's own sign-in pages, where staff sign in, counted as what members type is (`sign_in.rs`).
//!
//! Zitadel asks here before it looks at a password or a code, and tells when one was right and when a sign-in is whole (its
//! Actions, infra/identity-zitadel). A refusal, no answer or a late one stops it before it looks. A browser someone came in
//! by has a count of its own, and all the others share one, so no one's guesses keep a person out of their own browser;
//! a new password starts every count anew. No one is locked, and who is in stays in.
//!
//! What was typed is in the call and is not read: only that it is there.

use anyhow::bail;
use aws_lc_rs::{
    constant_time::verify_slices_are_equal,
    digest::{digest, SHA256},
    hmac,
};
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use chrono::Utc;
use serde::{de::IgnoredAny, Deserialize};
use serde_json::{json, Value};
use service_shell::Problem;
use sqlx::PgPool;

use crate::{
    access::{came_in, has_come_in},
    document::hex,
    sign_in::{an_id, error_id, Records as _, Turned, ZitadelDirectory, WRONG_A_MINUTE},
    Answer, AppState,
};

/// How far the time a call was signed at may be from now: Zitadel's own tolerance.
const SIGNED_WITHIN_SECONDS: u64 = 300;

/// How often the login page (v4.23.2) asks of what was typed once: when the session it has refuses it, again with a new one.
/// So a person's hand finds no limit here that it does not find at the members' form.
const ASKS_OF_ONE: i32 = 2;

/// The gRPC code of an answer that there is no such thing.
const NOT_FOUND: u8 = 5;

/// The longest browser id that is counted by.
const LONGEST_BROWSER: usize = 200;

/// Zitadel's call, as far as it is read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Call {
    full_method: String,
    /// The machine user whose token asks Zitadel.
    #[serde(rename = "userID", default)]
    asks: String,
    request: Asked,
    /// Zitadel has answered: what was asked was right.
    response: Option<IgnoredAny>,
}

/// A `CreateSession`, a `SetSession` or a `CreateCallback`.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Asked {
    session_id: String,
    checks: Checks,
    user_agent: UserAgent,
    /// The session a `CreateCallback` finishes with.
    session: Finished,
}

/// What a session is asked to check: of what is typed, whether it is there.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Checks {
    user: UserAsked,
    password: Option<IgnoredAny>,
    totp: Option<IgnoredAny>,
    otp_sms: Option<IgnoredAny>,
    otp_email: Option<IgnoredAny>,
    recovery_code: Option<IgnoredAny>,
}

impl Checks {
    /// Whether one of them can be guessed.
    const fn guessable(&self) -> bool {
        self.password.is_some()
            || self.totp.is_some()
            || self.otp_sms.is_some()
            || self.otp_email.is_some()
            || self.recovery_code.is_some()
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct UserAsked {
    user_id: String,
    login_name: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct UserAgent {
    fingerprint_id: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Finished {
    session_id: String,
}

/// Whose try it is, and by which browser.
struct Who {
    user: String,
    /// What the login page keeps in the browser; empty when it has none.
    browser: String,
    /// When their password was last set; empty when it never was.
    password_set_at: String,
}

impl Who {
    /// What their own browser is counted by.
    fn own(&self) -> Option<Vec<u8>> {
        (1..=LONGEST_BROWSER)
            .contains(&self.browser.len())
            .then(|| self.counted(&self.browser))
    }

    /// What every browser they never came in by is counted by.
    fn others(&self) -> Vec<u8> {
        self.counted("")
    }

    fn counted(&self, browser: &str) -> Vec<u8> {
        let said = format!("hosted {} {browser} {}", self.user, self.password_set_at);
        digest(&SHA256, said.as_bytes()).as_ref().to_vec()
    }
}

/// The counting of what is typed on Zitadel's pages.
pub struct HostedSignIn {
    directory: ZitadelDirectory,
    pool: PgPool,
    /// What Zitadel signs its calls by.
    key: hmac::Key,
    /// This service's own login client, whose sign-ins it has counted already.
    ours: String,
}

impl HostedSignIn {
    /// Counts in `pool`, reading sessions and users of `directory`, what Zitadel tells it signed by `key`, but for what the
    /// machine user `ours` asked of Zitadel.
    #[must_use]
    pub fn new(directory: ZitadelDirectory, pool: PgPool, key: &str, ours: String) -> Self {
        Self {
            directory,
            pool,
            key: hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes()),
            ours,
        }
    }

    /// Whether `said`, the call's `ZITADEL-Signature` (`t=<Unix time>,v1=<HMAC of "<time>.<body>">`), is Zitadel's for `body`
    /// around `now`.
    fn signed(&self, said: &str, body: &[u8], now: i64) -> bool {
        let parts = || said.split(',').filter_map(|part| part.split_once('='));
        let Some(at) =
            parts().find_map(|(name, at)| at.parse::<i64>().ok().filter(|_| name == "t"))
        else {
            return false;
        };
        if now.abs_diff(at) > SIGNED_WITHIN_SECONDS {
            return false;
        }
        let mut signing = hmac::Context::with_key(&self.key);
        signing.update(format!("{at}.").as_bytes());
        signing.update(body);
        let ours = hex(signing.sign().as_ref());
        parts().any(|(name, theirs)| {
            name == "v1" && verify_slices_are_equal(ours.as_bytes(), theirs.as_bytes()).is_ok()
        })
    }

    /// Hears `call`: `Err` when what was typed is not to be looked at.
    async fn hear(&self, call: &Call) -> anyhow::Result<Result<(), Turned>> {
        if call.asks == self.ours {
            return Ok(Ok(()));
        }
        let was_right = call.response.is_some();
        if was_right && call.full_method.ends_with("/CreateCallback") {
            // Every factor asked of them was right: only then is a browser theirs.
            let who = self.of_session(&call.request.session.session_id).await?;
            if let Some(own) = who.as_ref().and_then(Who::own) {
                came_in(&self.pool, &own).await?;
            }
            return Ok(Ok(()));
        }
        if !call.request.checks.guessable() {
            return Ok(Ok(()));
        }
        // No one's: Zitadel says so itself.
        let Some(who) = self.who(&call.request).await? else {
            return Ok(Ok(()));
        };
        let counted = match who.own() {
            Some(own) if has_come_in(&self.pool, &own).await? => own,
            _ => who.others(),
        };
        if was_right {
            self.pool.not_wrong(&counted).await?;
            return Ok(Ok(()));
        }
        self.pool
            .tried(&counted, WRONG_A_MINUTE * ASKS_OF_ONE)
            .await
    }

    /// Whose check `asked` is: the session's user's, and of a session that has none yet the one's it names.
    async fn who(&self, asked: &Asked) -> anyhow::Result<Option<Who>> {
        if let Some(who) = self.of_session(&asked.session_id).await? {
            return Ok(Some(who));
        }
        let UserAsked {
            user_id,
            login_name,
        } = &asked.checks.user;
        let user = if login_name.is_empty() {
            Some(user_id.clone())
        } else {
            self.directory.user_by_login_name(login_name).await?
        };
        match user {
            Some(user) => {
                self.of_user(user, asked.user_agent.fingerprint_id.clone())
                    .await
            }
            None => Ok(None),
        }
    }

    async fn of_session(&self, session: &str) -> anyhow::Result<Option<Who>> {
        match self.directory.user_of_session(session).await? {
            Some((user, browser)) => self.of_user(user, browser).await,
            None => Ok(None),
        }
    }

    async fn of_user(&self, user: String, browser: String) -> anyhow::Result<Option<Who>> {
        let set_at = self.directory.password_changed_at(&user).await?;
        Ok(set_at.map(|password_set_at| Who {
            user,
            browser,
            password_set_at,
        }))
    }
}

impl ZitadelDirectory {
    /// The user of the session `session`, and the browser it was made in; none when there is none.
    async fn user_of_session(&self, session: &str) -> anyhow::Result<Option<(String, String)>> {
        let Some(body) = self
            .found(&format!("/v2/sessions/{session}"), session)
            .await?
        else {
            return Ok(None);
        };
        let session = &body["session"];
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let user = text(&session["factors"]["user"]["id"]);
        Ok((!user.is_empty()).then(|| (user, text(&session["userAgent"]["fingerprintId"]))))
    }

    /// When the password of `user` was last set, empty when it never was; none when there is no such user.
    async fn password_changed_at(&self, user: &str) -> anyhow::Result<Option<String>> {
        let found = self.found(&format!("/v2/users/{user}"), user).await?;
        Ok(found.map(|body| {
            let set_at = body["user"]["human"]["passwordChanged"].as_str();
            set_at.unwrap_or_default().to_owned()
        }))
    }

    /// The user who signs in by `name`, in whichever organization.
    async fn user_by_login_name(&self, name: &str) -> anyhow::Result<Option<String>> {
        let named = json!({ "loginName": name, "method": "TEXT_QUERY_METHOD_EQUALS_IGNORE_CASE" });
        let request = self
            .api
            .request(reqwest::Method::POST, "/v2/users")
            .json(&json!({ "queries": [{ "loginNameQuery": named }] }));
        match self.send(request, "ListUsers").await? {
            Ok(body) => Ok(body["result"][0]["userId"].as_str().map(str::to_owned)),
            Err(body) => bail!("Zitadel refused ListUsers: {}", error_id(&body)),
        }
    }

    /// What is at `path`, of the id `id`; none when Zitadel says it has no such thing, and an error when it says anything else.
    async fn found(&self, path: &str, id: &str) -> anyhow::Result<Option<Value>> {
        if id.is_empty() {
            return Ok(None);
        }
        if !an_id(id) {
            bail!("an id of another shape than Zitadel's");
        }
        let request = self.api.request(reqwest::Method::GET, path);
        match self.send(request, "a read by id").await? {
            Ok(body) => Ok(Some(body)),
            Err(body) if body["code"] == NOT_FOUND => Ok(None),
            Err(body) => bail!("Zitadel refused a read by id: {}", error_id(&body)),
        }
    }
}

/// Zitadel's word of what is typed on its own pages: `204`, and it looks at it. Any other answer stops it.
///
/// In no document: nothing of ours calls it, and no address of ours leads to it from outside.
#[utoipa::path(
    post,
    path = "/internal/hosted-sign-in",
    operation_id = "hearHostedSignIn",
    request_body = String,
    responses((status = 204, description = "들었다."))
)]
pub(crate) async fn hear(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Answer<StatusCode> {
    let hosted = state.hosted_sign_in.as_ref().ok_or_else(|| {
        Problem::unavailable(anyhow::anyhow!("no word of Zitadel's pages is taken"))
    })?;
    let signature = headers
        .get("zitadel-signature")
        .and_then(|said| said.to_str().ok());
    if !signature.is_some_and(|said| hosted.signed(said, &body, Utc::now().timestamp())) {
        return Err(Turned::Refused.into());
    }
    // Why it does not read is not said: the reason may quote what was typed.
    let call: Call = serde_json::from_slice(&body).map_err(|_| Turned::Refused)?;
    match hosted.hear(&call).await {
        Ok(heard) => heard?,
        // Whoever was right is in already: a count that is not put right keeps no one out.
        Err(error) if call.response.is_some() => {
            tracing::warn!(error = %error, "what was right stayed counted");
        }
        Err(error) => return Err(Problem::unavailable(error)),
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call as Zitadel v4.23.2 writes one, and its signature by `synthetic-key` at 1800000000.
    const CALL: &str = r#"{"fullMethod":"/zitadel.session.v2.SessionService/SetSession","userID":"1","request":{"sessionId":"2","checks":{"password":{"password":"hapseong"}}}}"#;
    const SIGNATURE: &str = "2ac48488b39f397ec72109fe145054dd2c6636a1ad8e362a2f875ec9f77a1e5e";

    #[test]
    fn a_call_reads_without_what_was_typed_in_it() -> serde_json::Result<()> {
        let call: Call = serde_json::from_str(CALL)?;
        assert!(call.request.checks.guessable() && call.response.is_none());
        assert_eq!(
            (call.asks.as_str(), call.request.session_id.as_str()),
            ("1", "2")
        );
        let looks_at_no_one = r#"{"fullMethod":"/a/CreateSession","request":{"checks":{"webAuthN":{}}},"response":{}}"#;
        let call: Call = serde_json::from_str(looks_at_no_one)?;
        assert!(!call.request.checks.guessable() && call.response.is_some());
        Ok(())
    }

    #[tokio::test]
    async fn only_zitadels_word_around_now_is_taken() -> anyhow::Result<()> {
        let api = crate::zitadel::Api::new("http://localhost".into(), "id".into(), "t".into())?;
        let hosted = HostedSignIn::new(
            ZitadelDirectory::new(api),
            PgPool::connect_lazy("postgres://localhost/none")?,
            "synthetic-key",
            String::new(),
        );
        let now = 1_800_000_000;
        let said = format!("t={now},v1={SIGNATURE}");
        assert!(hosted.signed(&said, CALL.as_bytes(), now + 300));
        // Two keys while one takes the other's place.
        assert!(hosted.signed(
            &format!("t={now},v1=00,v1={SIGNATURE}"),
            CALL.as_bytes(),
            now
        ));
        for (said, body, at) in [
            (said.as_str(), CALL, now + 301),
            (said.as_str(), CALL, now - 301),
            (said.as_str(), "{}", now),
            (&format!("t={},v1={SIGNATURE}", now + 1), CALL, now),
            (&format!("v1={SIGNATURE}"), CALL, now),
            (&format!("t={now}"), CALL, now),
            ("", CALL, now),
        ] {
            assert!(!hosted.signed(said, body.as_bytes(), at), "{said}");
        }
        Ok(())
    }
}
