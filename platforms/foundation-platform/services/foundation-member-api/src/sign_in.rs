//! A member's sign-in on the product's own screens.
//!
//! Zitadel's "custom login UI": the Session API, then the OIDC auth request's callback. The product's web starts OIDC
//! as before; Zitadel sends the browser to the web's login page with the auth request's id; the web's server asks
//! here, and this service, the one holder of the login client's token (`IAM_LOGIN_CLIENT`, an instance role), checks
//! the person and finishes the request. Zitadel then redirects to the web's callback with the code.
//!
//! The login client may act on any organization, so every route first holds the request to the members': its client is
//! one of the member apps and its scope names the members' organization, and the person signed in is a user of the
//! members' organization. A staff user is refused here whatever their password.
//!
//! A member types the e-mail they set (or a name code gave them): Zitadel knows a number alone.
//!
//! The routes answer the product's API alone (their door), so no one on the internet checks a password here past the
//! web's limits.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, ensure, Context};
use async_trait::async_trait;
use aws_lc_rs::{
    constant_time::verify_slices_are_equal,
    digest::{digest, SHA256},
};
use axum::extract::State;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use service_shell::{Json, Problem};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    consent,
    vault::Vault,
    zitadel::{new_number, numbered_user},
    Answer, AppState,
};

/// An OIDC auth request, as far as a sign-in reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthRequest {
    /// The app that asked.
    pub client_id: String,
    /// The scopes it asked for (an organization's is `urn:zitadel:iam:org:id:<id>`).
    pub scope: Vec<String>,
}

/// An external identity provider a member may sign in with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Idp {
    /// Zitadel's id of the provider.
    pub id: String,
    /// Its name, as the policy file gives it (`kakao`, `naver`, `google`).
    pub name: String,
}

/// A checked session: what finishes an auth request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// The session's id.
    pub id: String,
    /// Its token, used once here and never shown.
    pub token: String,
}

/// What a check of a person answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checked {
    /// The person is who they said.
    Session(Session),
    /// The name or the password is wrong (one answer for both: no name is confirmed).
    Wrong,
    /// Too many wrong passwords: the lockout policy locked the user.
    Locked,
}

/// A finished external login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Intent {
    /// The user the provider's account is linked to, if any.
    pub user_id: Option<String>,
    /// The provider.
    pub idp: String,
    /// The provider's id of the account.
    pub account: String,
}

/// Zitadel as the login client reaches it.
#[async_trait]
pub trait Directory: Send + Sync {
    /// The auth request `id`; none when Zitadel knows no such request (expired or finished).
    async fn auth_request(&self, id: &str) -> anyhow::Result<Option<AuthRequest>>;
    /// The organization of the user `user`; none when there is no such user.
    async fn user_organization(&self, user: &str) -> anyhow::Result<Option<String>>;
    /// The user named `name` in `organization`; none when there is none.
    async fn user_by_name(&self, organization: &str, name: &str) -> anyhow::Result<Option<String>>;
    /// A session for `user` checked by `password`.
    async fn password_session(&self, user: &str, password: &str) -> anyhow::Result<Checked>;
    /// A session for `user` checked by the finished external login `intent`.
    async fn intent_session(
        &self,
        user: &str,
        intent: &str,
        token: &str,
    ) -> anyhow::Result<Checked>;
    /// Finishes the auth request `request` with `session`: the URL the browser goes to next; none when it is over
    /// already (the form sent twice).
    async fn callback(&self, request: &str, session: &Session) -> anyhow::Result<Option<String>>;
    /// The external providers `organization`'s login policy offers.
    async fn active_idps(&self, organization: &str) -> anyhow::Result<Vec<Idp>>;
    /// Starts an external login with `idp`: the provider's URL.
    async fn start_intent(&self, idp: &str, success: &str, failure: &str)
        -> anyhow::Result<String>;
    /// The finished external login `intent`; none when its token does not match.
    async fn retrieve_intent(&self, intent: &str, token: &str) -> anyhow::Result<Option<Intent>>;
    /// Makes the user `request` (an `AddHumanUser` body): its id.
    async fn create_user(&self, request: Value) -> anyhow::Result<String>;
    /// Gives `user` the password `password`: whether the policy took it.
    async fn set_password(&self, user: &str, password: &str) -> anyhow::Result<bool>;
}

/// Whose sign-in an e-mail is.
#[async_trait]
pub trait Emails: Send + Sync {
    /// The user of the member who confirmed `email`; none when it is no one's.
    async fn sign_in_of(&self, email: &str) -> anyhow::Result<Option<String>>;
}

/// Where a sign-in is recorded, and the wrong passwords are counted.
#[async_trait]
pub trait Records: Send + Sync {
    /// Records that `user` signed in now.
    async fn signed_in(&self, user: &str) -> anyhow::Result<()>;
    /// When the member of `user` last set a password with us; none when they never did.
    async fn password_set_at(&self, user: &str) -> anyhow::Result<Option<String>>;
    /// Counts a try of `counted`, which takes `a_minute` of them in one, before it is checked, so tries sent together are
    /// all counted: `Err` when it rests.
    async fn tried(&self, counted: &[u8], a_minute: i32) -> anyhow::Result<Result<(), Turned>>;
    /// Takes back a try of `counted` that was not a wrong password.
    async fn not_wrong(&self, counted: &[u8]) -> anyhow::Result<()>;
}

/// Why no one is signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turned {
    /// The auth request is gone (expired or already finished): start again.
    Gone,
    /// Not a member's request, or not a member: refused.
    Refused,
    /// The name or the password is wrong, or the external login is not theirs.
    Wrong,
    /// The user is locked by an administrator (wrong passwords never lock one).
    Locked,
    /// It rests for up to a minute after [`WRONG_A_MINUTE`] wrong passwords, whether a user has the name or not.
    Resting,
    /// It rests for up to a day after [`WRONG_A_DAY`]: who sets a new password signs in at once.
    RestingToday,
    /// No one's external login yet, and no new member is taken before the sign-up is open.
    NotOpen,
}

/// The longest password a member may have (Zitadel's own limit).
// shortcut: the OpenAPI document of `NewPassword` says it again, until utoipa reads a constant there.
pub(crate) const LONGEST_PASSWORD: usize = 200;

/// The wrong passwords one count takes in a minute, and in a day: past what a person types by hand.
pub(crate) const WRONG_A_MINUTE: i32 = 10;
pub(crate) const WRONG_A_DAY: i32 = 100;

/// The longest value a browser is known by.
const LONGEST_KNOWN: usize = 200;

/// The longest name typed that is looked for: no e-mail is longer.
const LONGEST_NAME: usize = 254;

/// 끝난 로그인.
// No `Debug`: the callback's code and the browser's value are secret.
#[derive(Serialize, ToSchema)]
pub struct SignInFinished {
    /// 브라우저를 보낼 앱의 callback 주소.
    pub callback_url: String,
    /// 이 회원이 들어온 브라우저라는 값. 부른 앱은 이 브라우저에만 두고, 비밀번호로 로그인할 때 함께 낸다.
    pub known_browser: String,
}

/// The members' sign-in.
pub struct SignIn {
    directory: Arc<dyn Directory>,
    emails: Arc<dyn Emails>,
    records: Arc<dyn Records>,
    vault: Arc<dyn Vault>,
    organization: String,
    clients: Vec<String>,
    origins: Vec<String>,
}

/// Whether `value` may be one Zitadel id in a path: letters, digits, `_` and `-` (`V2_<number>` for an auth request,
/// a number for an intent), so no id reaches another of Zitadel's paths.
pub(crate) fn an_id(value: &str) -> bool {
    (1..=200).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

impl SignIn {
    /// Sign-ins to `organization` through `directory`, an e-mail found by `emails` and each kept in `records`, a browser
    /// known by the word of `vault`, for the member apps `clients`, sending a person back only to `origins` (the browser
    /// origins).
    #[must_use]
    pub fn new(
        directory: Arc<dyn Directory>,
        emails: Arc<dyn Emails>,
        records: Arc<dyn Records>,
        vault: Arc<dyn Vault>,
        organization: String,
        clients: Vec<String>,
        origins: Vec<String>,
    ) -> Self {
        Self {
            directory,
            emails,
            records,
            vault,
            organization,
            clients,
            origins,
        }
    }

    /// Whether `request` is a member app's request to the members' organization: `None` when it is gone.
    async fn ours(&self, request: &str) -> anyhow::Result<Option<bool>> {
        if !an_id(request) {
            return Ok(None);
        }
        let Some(found) = self.directory.auth_request(request).await? else {
            return Ok(None);
        };
        let scope = format!("urn:zitadel:iam:org:id:{}", self.organization);
        Ok(Some(
            self.clients.contains(&found.client_id) && found.scope.contains(&scope),
        ))
    }

    /// Whether `user` is a member's sign-in (a user of the members' organization).
    async fn a_member(&self, user: &str) -> anyhow::Result<bool> {
        Ok(self.directory.user_organization(user).await?.as_deref()
            == Some(self.organization.as_str()))
    }

    /// A new value for a browser the member's user `user` came in by.
    ///
    /// # Errors
    /// The store or the vault could not be asked.
    pub async fn known_browser(&self, user: &str) -> anyhow::Result<String> {
        self.known(user, &Uuid::new_v4().simple().to_string()).await
    }

    /// `nonce` and the vault's word that `user` came in by the browser that holds it: no one makes one up, another
    /// member's is none, and a new password ends them all.
    async fn known(&self, user: &str, nonce: &str) -> anyhow::Result<String> {
        let since = self
            .records
            .password_set_at(user)
            .await?
            .unwrap_or_default();
        let word = self
            .vault
            .proof(&format!("known {user} {nonce} {since}"))
            .await?;
        Ok(format!("{nonce}.{}", URL_SAFE_NO_PAD.encode(word)))
    }

    /// What the wrong passwords for `name`, `user`'s if anyone's, are counted by: a browser `user` came in by before has
    /// a count of its own, and all the others one together, so no one's guesses keep a member out of their own browser.
    // shortcut: a browser holds the value of the last member who came in by it; two members of one browser would each
    // need theirs once such are seen to be kept out.
    async fn counted(
        &self,
        user: Option<&str>,
        name: &str,
        given: Option<&str>,
    ) -> anyhow::Result<Vec<u8>> {
        let nonce = given
            .filter(|given| given.len() <= LONGEST_KNOWN)
            .and_then(|given| given.split_once('.'));
        if let (Some(user), Some(given), Some((nonce, _))) = (user, given, nonce) {
            let known = self.known(user, nonce).await?;
            if verify_slices_are_equal(known.as_bytes(), given.as_bytes()).is_ok() {
                return Ok(digest(&SHA256, known.as_bytes()).as_ref().to_vec());
            }
        }
        let name = name.trim().to_lowercase();
        self.vault.proof(&format!("wrong {name}")).await
    }

    /// Finishes `request` with what a check of the member's user `user` answered, and records it. One suspended or who left signs in too: the
    /// web asks what they are (`/v1/me/standing`).
    async fn finish(
        &self,
        request: &str,
        user: &str,
        checked: Checked,
    ) -> anyhow::Result<Result<SignInFinished, Turned>> {
        let session = match checked {
            Checked::Session(session) => session,
            Checked::Wrong => return Ok(Err(Turned::Wrong)),
            Checked::Locked => return Ok(Err(Turned::Locked)),
        };
        let known_browser = self.known_browser(user).await?;
        let Some(callback_url) = self.directory.callback(request, &session).await? else {
            return Ok(Err(Turned::Gone));
        };
        // The person is in already: a record that fails keeps no one out.
        if let Err(error) = self.records.signed_in(user).await {
            tracing::warn!(error = %error, "a sign-in was not recorded");
        }
        Ok(Ok(SignInFinished {
            callback_url,
            known_browser,
        }))
    }

    /// The providers a member may sign in with for `request`: `Err(turned)` when the request is gone or not ours.
    ///
    /// # Errors
    /// Zitadel could not be asked.
    pub async fn options(&self, request: &str) -> anyhow::Result<Result<Vec<Idp>, Turned>> {
        match self.ours(request).await? {
            None => Ok(Err(Turned::Gone)),
            Some(false) => Ok(Err(Turned::Refused)),
            Some(true) => Ok(Ok(self.directory.active_idps(&self.organization).await?)),
        }
    }

    /// Signs in with a member's e-mail, or a synthetic member's name, and a password, from the browser that holds
    /// `known`.
    ///
    /// # Errors
    /// Zitadel could not be asked.
    pub async fn password(
        &self,
        request: &str,
        name: &str,
        password: &str,
        known: Option<&str>,
    ) -> anyhow::Result<Result<SignInFinished, Turned>> {
        match self.ours(request).await? {
            None => return Ok(Err(Turned::Gone)),
            Some(false) => return Ok(Err(Turned::Refused)),
            Some(true) => {}
        }
        if name.len() > LONGEST_NAME {
            return Ok(Err(Turned::Wrong));
        }
        let user = self.user(name).await?;
        let counted = self.counted(user.as_deref(), name, known).await?;
        if let Err(resting) = self.records.tried(&counted, WRONG_A_MINUTE).await? {
            return Ok(Err(resting));
        }
        // No one's: Zitadel fails on one too long, which would say whose name has a password.
        if password.is_empty() || password.len() > LONGEST_PASSWORD {
            return Ok(Err(Turned::Wrong));
        }
        let answer = self.check_password(request, user, password).await;
        if !matches!(answer, Ok(Err(Turned::Wrong))) {
            // Whoever was right is in already: a count that is not put right keeps no one out.
            if let Err(error) = self.records.not_wrong(&counted).await {
                tracing::warn!(error = %error, "a right password stayed counted");
            }
        }
        answer
    }

    /// The user `name` signs in, none when it is no one's.
    async fn user(&self, name: &str) -> anyhow::Result<Option<String>> {
        if name.contains('@') {
            self.emails.sign_in_of(name).await
        } else {
            // Found in the members' organization alone: a staff user of the same name is never reached.
            self.directory.user_by_name(&self.organization, name).await
        }
    }

    /// Finishes `request` when `user` is a member and `password` theirs.
    async fn check_password(
        &self,
        request: &str,
        user: Option<String>,
        password: &str,
    ) -> anyhow::Result<Result<SignInFinished, Turned>> {
        let Some(user) = user else {
            return Ok(Err(Turned::Wrong));
        };
        if !self.a_member(&user).await? {
            return Ok(Err(Turned::Refused));
        }
        let checked = self.directory.password_session(&user, password).await?;
        self.finish(request, &user, checked).await
    }

    /// A new user of the members' organization, a number with no way in yet: its id.
    ///
    /// # Errors
    /// Zitadel could not be asked.
    pub async fn new_user(&self) -> anyhow::Result<String> {
        self.directory
            .create_user(numbered_user(&new_number(), &self.organization))
            .await
    }

    /// Gives the member's user `user` the password `password`: whether the policy took it.
    ///
    /// # Errors
    /// Zitadel could not be asked, or `user` is not of the members' organization.
    pub async fn set_password(&self, user: &str, password: &str) -> anyhow::Result<bool> {
        ensure!(self.a_member(user).await?, "not a member's sign-in");
        self.directory.set_password(user, password).await
    }

    /// Starts an external login with `idp`, back to `success` or `failure`: the provider's URL, or `Err(turned)`.
    ///
    /// # Errors
    /// Zitadel could not be asked.
    pub async fn start(
        &self,
        request: &str,
        idp: &str,
        success: &str,
        failure: &str,
    ) -> anyhow::Result<Result<String, Turned>> {
        let idps = match self.options(request).await? {
            Ok(idps) => idps,
            Err(turned) => return Ok(Err(turned)),
        };
        // Only the members' providers, and back only to the product's own pages: no open redirect.
        if !idps.iter().any(|offered| offered.id == idp)
            || ![success, failure]
                .iter()
                .all(|url| self.ours_to_return_to(url))
        {
            return Ok(Err(Turned::Refused));
        }
        Ok(Ok(self
            .directory
            .start_intent(idp, success, failure)
            .await?))
    }

    /// Whether `url` is on one of the browser origins.
    fn ours_to_return_to(&self, url: &str) -> bool {
        reqwest::Url::parse(url).is_ok_and(|url| {
            let origin = url.origin().ascii_serialization();
            self.origins.contains(&origin)
        })
    }

    /// Finishes an external login: the provider's account signs in as its user, or as a new number
    /// when it has none yet (joined to an existing member later by identity verification, `link`) and `joins`: whether the
    /// sign-up is open.
    ///
    /// # Errors
    /// Zitadel could not be asked.
    pub async fn finish_idp(
        &self,
        request: &str,
        intent: &str,
        token: &str,
        joins: bool,
    ) -> anyhow::Result<Result<SignInFinished, Turned>> {
        match self.ours(request).await? {
            None => return Ok(Err(Turned::Gone)),
            Some(false) => return Ok(Err(Turned::Refused)),
            Some(true) => {}
        }
        if !an_id(intent) {
            return Ok(Err(Turned::Refused));
        }
        let Some(found) = self.directory.retrieve_intent(intent, token).await? else {
            return Ok(Err(Turned::Refused));
        };
        let user = if let Some(user) = found.user_id {
            if !self.a_member(&user).await? {
                return Ok(Err(Turned::Refused));
            }
            user
        } else if !joins {
            return Ok(Err(Turned::NotOpen));
        } else {
            let id = new_number();
            let mut new_user = numbered_user(&id, &self.organization);
            // The account's name at the provider is the person's: the number stands for it.
            new_user["idpLinks"] =
                json!([{ "idpId": found.idp, "userId": found.account, "userName": id }]);
            self.directory.create_user(new_user).await?
        };
        let checked = self.directory.intent_session(&user, intent, token).await?;
        self.finish(request, &user, checked).await
    }
}

/// Zitadel could not be asked: no answer, or a failure of its own (5xx). Said of nothing else, so a refusal we do not
/// know is not told as a server out of reach.
#[derive(Debug)]
struct Unreachable(String);

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreachable {}

/// Zitadel's session, OIDC, settings and user services as the login client.
pub struct ZitadelDirectory {
    pub(crate) api: crate::zitadel::Api,
}

impl ZitadelDirectory {
    /// Zitadel through `api` (the login client's token).
    #[must_use]
    pub const fn new(api: crate::zitadel::Api) -> Self {
        Self { api }
    }

    /// Sends `request`: its JSON on success, `Err(body)` with Zitadel's error body on a 4xx.
    pub(crate) async fn send(
        &self,
        request: reqwest::RequestBuilder,
        what: &str,
    ) -> anyhow::Result<Result<Value, Value>> {
        let answer = request
            .send()
            .await
            .with_context(|| Unreachable(format!("Zitadel did not answer {what}")))?;
        let status = answer.status();
        let body: Value = answer.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(Ok(body));
        }
        if status.is_client_error() {
            return Ok(Err(body));
        }
        Err(Unreachable(format!("Zitadel failed at {what}: HTTP {status}")).into())
    }

    /// A session checked by `checks` for `user`.
    async fn session(&self, user: &str, checks: Value) -> anyhow::Result<Checked> {
        let mut checks = checks;
        checks["user"] = json!({ "userId": user });
        let answer = self
            .send(
                self.api
                    .request(reqwest::Method::POST, "/v2/sessions")
                    .json(&json!({ "checks": checks })),
                "CreateSession",
            )
            .await?;
        match answer {
            Ok(body) => Ok(Checked::Session(Session {
                id: body["sessionId"]
                    .as_str()
                    .context("CreateSession gave no id")?
                    .to_owned(),
                token: body["sessionToken"]
                    .as_str()
                    .context("CreateSession gave no token")?
                    .to_owned(),
            })),
            Err(body) => {
                let id = error_id(&body);
                match id.as_str() {
                    // The lock itself, and a user it (or an administrator) made inactive.
                    "COMMAND-JLK35" | "COMMAND-SFA3t" | "SESSION-Gj4ko" => Ok(Checked::Locked),
                    // The password, or none made yet; the user gone; an external login unfinished, expired or another
                    // user's.
                    "COMMAND-3M0fs" | "COMMAND-3nJ4t" | "COMMAND-Df4b3" | "COMMAND-Df4bw"
                    | "COMMAND-SAf42" | "COMMAND-O8xk3w" => Ok(Checked::Wrong),
                    _ => bail!("Zitadel refused CreateSession: {id}"),
                }
            }
        }
    }
}

/// Zitadel's error id (`COMMAND-…`), never its message: that is a sentence in the instance's language.
pub(crate) fn error_id(body: &Value) -> String {
    body["details"][0]["id"]
        .as_str()
        .unwrap_or("no id")
        .to_owned()
}

#[async_trait]
impl Directory for ZitadelDirectory {
    async fn auth_request(&self, id: &str) -> anyhow::Result<Option<AuthRequest>> {
        let request = self.api.request(
            reqwest::Method::GET,
            &format!("/v2/oidc/auth_requests/{id}"),
        );
        let body = match self.send(request, "GetAuthRequest").await? {
            Ok(body) => body,
            Err(body) => {
                return match error_id(&body).as_str() {
                    "QUERY-Thee9" => Ok(None),
                    id => bail!("Zitadel refused GetAuthRequest: {id}"),
                }
            }
        };
        let found = &body["authRequest"];
        Ok(Some(AuthRequest {
            client_id: found["clientId"].as_str().unwrap_or_default().to_owned(),
            scope: found["scope"]
                .as_array()
                .map(|scope| {
                    scope
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
        }))
    }

    async fn user_organization(&self, user: &str) -> anyhow::Result<Option<String>> {
        let request = self
            .api
            .request(reqwest::Method::GET, &format!("/v2/users/{user}"));
        let Ok(body) = self.send(request, "GetUserByID").await? else {
            return Ok(None);
        };
        Ok(body["user"]["details"]["resourceOwner"]
            .as_str()
            .map(str::to_owned))
    }

    async fn user_by_name(&self, organization: &str, name: &str) -> anyhow::Result<Option<String>> {
        let query = json!({ "queries": [
            { "organizationIdQuery": { "organizationId": organization } },
            { "userNameQuery": { "userName": name, "method": "TEXT_QUERY_METHOD_EQUALS_IGNORE_CASE" } },
        ] });
        let request = self
            .api
            .request(reqwest::Method::POST, "/v2/users")
            .json(&query);
        let body = match self.send(request, "ListUsers").await? {
            Ok(body) => body,
            Err(body) => bail!("Zitadel refused ListUsers: {}", error_id(&body)),
        };
        let users = body["result"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        // Exactly one, or none: a name two users share signs in neither.
        Ok(match users {
            [user] => user["userId"].as_str().map(str::to_owned),
            _ => None,
        })
    }

    async fn password_session(&self, user: &str, password: &str) -> anyhow::Result<Checked> {
        self.session(user, json!({ "password": { "password": password } }))
            .await
    }

    async fn intent_session(
        &self,
        user: &str,
        intent: &str,
        token: &str,
    ) -> anyhow::Result<Checked> {
        self.session(
            user,
            json!({ "idpIntent": { "idpIntentId": intent, "idpIntentToken": token } }),
        )
        .await
    }

    async fn callback(&self, request: &str, session: &Session) -> anyhow::Result<Option<String>> {
        let body = json!({ "session": { "sessionId": session.id, "sessionToken": session.token } });
        let request = self
            .api
            .request(
                reqwest::Method::POST,
                &format!("/v2/oidc/auth_requests/{request}"),
            )
            .json(&body);
        match self.send(request, "CreateCallback").await? {
            Ok(body) => Ok(Some(
                body["callbackUrl"]
                    .as_str()
                    .context("CreateCallback gave no URL")?
                    .to_owned(),
            )),
            Err(body) => match error_id(&body).as_str() {
                // Finished already, finished by another at this moment, or no such request.
                "COMMAND-Sx208nt" | "COMMAND-SFwd2" | "COMMAND-jae5P" => Ok(None),
                id => bail!("Zitadel refused CreateCallback: {id}"),
            },
        }
    }

    async fn active_idps(&self, organization: &str) -> anyhow::Result<Vec<Idp>> {
        let request = self
            .api
            .request(reqwest::Method::GET, "/v2/settings/login/idps")
            .query(&[("ctx.orgId", organization)]);
        let body = match self.send(request, "GetActiveIdentityProviders").await? {
            Ok(body) => body,
            Err(body) => bail!(
                "Zitadel refused GetActiveIdentityProviders: {}",
                error_id(&body)
            ),
        };
        Ok(body["identityProviders"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|idp| {
                Some(Idp {
                    id: idp["id"].as_str()?.to_owned(),
                    name: idp["name"].as_str()?.to_owned(),
                })
            })
            .collect())
    }

    async fn start_intent(
        &self,
        idp: &str,
        success: &str,
        failure: &str,
    ) -> anyhow::Result<String> {
        let body =
            json!({ "idpId": idp, "urls": { "successUrl": success, "failureUrl": failure } });
        let request = self
            .api
            .request(reqwest::Method::POST, "/v2/idp_intents")
            .json(&body);
        match self.send(request, "StartIdentityProviderIntent").await? {
            Ok(body) => Ok(body["authUrl"]
                .as_str()
                .context("the intent gave no URL")?
                .to_owned()),
            Err(body) => bail!(
                "Zitadel refused StartIdentityProviderIntent: {}",
                error_id(&body)
            ),
        }
    }

    async fn retrieve_intent(&self, intent: &str, token: &str) -> anyhow::Result<Option<Intent>> {
        let request = self
            .api
            .request(reqwest::Method::POST, &format!("/v2/idp_intents/{intent}"))
            .json(&json!({ "idpIntentToken": token }));
        let Ok(body) = self.send(request, "RetrieveIdentityProviderIntent").await? else {
            return Ok(None);
        };
        Ok(Some(Intent {
            user_id: body["userId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            idp: body["idpInformation"]["idpId"]
                .as_str()
                .context("the intent names no provider")?
                .to_owned(),
            account: body["idpInformation"]["userId"]
                .as_str()
                .context("the intent names no account")?
                .to_owned(),
        }))
    }

    async fn create_user(&self, request: Value) -> anyhow::Result<String> {
        let request = self
            .api
            .request(reqwest::Method::POST, "/v2/users/human")
            .json(&request);
        match self.send(request, "AddHumanUser").await? {
            Ok(body) => Ok(body["userId"]
                .as_str()
                .context("AddHumanUser gave no id")?
                .to_owned()),
            Err(body) => bail!("Zitadel refused AddHumanUser: {}", error_id(&body)),
        }
    }

    async fn set_password(&self, user: &str, password: &str) -> anyhow::Result<bool> {
        let request = self
            .api
            .request(reqwest::Method::POST, &format!("/v2/users/{user}/password"))
            .json(&json!({ "newPassword": { "password": password, "changeRequired": false } }));
        match self.send(request, "SetPassword").await? {
            Ok(_) => Ok(true),
            Err(body) => match error_id(&body).as_str() {
                // Too short, or without a lower or upper case letter, a number or a symbol.
                "DOMAIN-HuJf6" | "DOMAIN-co3Xw" | "DOMAIN-VoaRj" | "DOMAIN-ZBv4H"
                | "DOMAIN-ZDLwA" => Ok(false),
                id => bail!("Zitadel refused SetPassword: {id}"),
            },
        }
    }
}

/// 로그인 요청 하나.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SignInRequest {
    /// Zitadel 의 로그인 요청(auth request) id.
    #[schema(min_length = 1)]
    auth_request: String,
}

/// 이메일과 비밀번호로 하는 로그인.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SignInPassword {
    /// Zitadel 의 로그인 요청(auth request) id.
    #[schema(min_length = 1)]
    auth_request: String,
    /// 회원의 이메일. 시험 회원은 그 아이디.
    #[schema(min_length = 1)]
    login_name: String,
    /// 비밀번호.
    #[schema(min_length = 1)]
    password: String,
    /// 이 브라우저가 앞서 받은 `known_browser`. 이 회원이 들어왔던 브라우저는 틀린 비밀번호를 따로 센다. 없거나 맞지 않으면 다른 브라우저들과 함께 센다.
    #[serde(default)]
    known_browser: Option<String>,
}

/// 외부 로그인 시작.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SignInStart {
    /// Zitadel 의 로그인 요청(auth request) id.
    #[schema(min_length = 1)]
    auth_request: String,
    /// 고른 제공자의 id.
    #[schema(min_length = 1)]
    idp_id: String,
    /// 끝나면 돌아올 주소.
    #[schema(min_length = 1)]
    success_url: String,
    /// 못 하면 돌아올 주소.
    #[schema(min_length = 1)]
    failure_url: String,
}

/// 외부 로그인 끝.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SignInFinish {
    /// Zitadel 의 로그인 요청(auth request) id.
    #[schema(min_length = 1)]
    auth_request: String,
    /// 돌아온 주소에 붙은 외부 로그인 id.
    #[schema(min_length = 1)]
    intent_id: String,
    /// 돌아온 주소에 붙은 외부 로그인 토큰.
    #[schema(min_length = 1)]
    intent_token: String,
}

/// 쓸 수 있는 외부 로그인 제공자.
#[derive(Serialize, ToSchema)]
pub struct SignInOptions {
    /// 제공자들.
    idps: Vec<Idp>,
}

/// 시작한 외부 로그인.
#[derive(Serialize, ToSchema)]
pub struct SignInStarted {
    /// 제공자의 로그인 주소.
    auth_url: String,
}

/// The members' sign-in, once it is set up.
pub(crate) fn ready(state: &AppState) -> Result<&SignIn, Problem> {
    state
        .sign_in
        .as_deref()
        .ok_or_else(|| Problem::unavailable(anyhow!("no login client is set up")))
}

/// What Zitadel answered, or that it could not be asked, or that it refused for a reason we do not know: its errors
/// name ids, never a name or a password.
pub(crate) fn answered<T>(asked: anyhow::Result<Result<T, Turned>>) -> Result<T, Problem> {
    Ok(asked.map_err(|error| {
        if error.is::<Unreachable>() {
            Problem::unavailable(error)
        } else {
            Problem::from(error)
        }
    })??)
}

/// 로그인 요청 하나에 회원이 쓸 수 있는 외부 로그인 제공자. 공짱 웹 서버가 우리 로그인 화면을 그릴 때 부른다.
#[utoipa::path(
    post,
    path = "/v1/sign-in/options",
    operation_id = "signInOptions",
    request_body = SignInRequest,
    responses(
        (status = 200, description = "회원 조직의 로그인 정책이 내놓는 외부 로그인 제공자(키가 들어온 것만).", body = SignInOptions),
        (status = 403, description = "code refused: 회원 앱의 회원 조직 요청이 아니거나 회원 조직 사용자가 아니다(직원 사용자는 여기서 로그인하지 못한다)."),
        (status = 404, description = "code gone: 로그인 요청(auth request)이 없거나 끝났다. 처음부터 다시 시작한다."),
    )
)]
pub(crate) async fn options(
    State(state): State<AppState>,
    Json(body): Json<SignInRequest>,
) -> Answer<Json<SignInOptions>> {
    let idps = answered(ready(&state)?.options(&body.auth_request).await)?;
    Ok(Json(SignInOptions { idps }))
}

/// How long a wrong name or password, or one that rests, takes at least: one no member has is told no sooner than one a
/// member has.
const WRONG_TAKES: Duration = Duration::from_secs(1);

/// 이메일과 비밀번호로 로그인(시험 회원은 아이디로). 회원 조직 안에서만 찾는다.
#[utoipa::path(
    post,
    path = "/v1/sign-in/password",
    operation_id = "signInWithPassword",
    request_body = SignInPassword,
    responses(
        (status = 200, description = "로그인 끝: 브라우저를 callback_url(앱의 callback, code 포함)로 보낸다.", body = SignInFinished),
        (status = 422, description = "code wrong: 이메일이나 비밀번호가 틀렸다(어느 쪽인지 말하지 않고, 없는 이메일도 같은 답이다)."),
        (status = 403, description = "code refused: 회원 앱의 회원 조직 요청이 아니거나 회원 조직 사용자가 아니다(직원 사용자는 여기서 로그인하지 못한다). code left: 탈퇴한 회원이다(로그인이 맞을 때만 말한다)."),
        (status = 404, description = "code gone: 로그인 요청(auth request)이 없거나 끝났다. 처음부터 다시 시작한다."),
        (status = 423, description = "code locked: 관리자가 잠근 계정이다(비밀번호를 틀려서는 잠기지 않는다)."),
        (status = 429, description = "code resting: 1분에 열 번 틀렸다. 1분 안에 풀린다. code resting_today: 하루에 백 번 틀렸다. 비밀번호를 다시 정하면 그 브라우저는 바로 들어온다. 이 회원이 들어왔던 브라우저는 제 것만, 나머지는 이메일이나 아이디마다 함께 센다(없는 것도 똑같이 답한다)."),
    )
)]
pub(crate) async fn password(
    State(state): State<AppState>,
    Json(body): Json<SignInPassword>,
) -> Answer<Json<SignInFinished>> {
    let asked = tokio::time::Instant::now();
    let signed_in = ready(&state)?
        .password(
            &body.auth_request,
            &body.login_name,
            &body.password,
            body.known_browser.as_deref(),
        )
        .await;
    if matches!(
        signed_in,
        Ok(Err(Turned::Wrong | Turned::Resting | Turned::RestingToday))
    ) {
        tokio::time::sleep_until(asked + WRONG_TAKES).await;
    }
    Ok(Json(answered(signed_in)?))
}

/// 외부 로그인(카카오·네이버·구글) 시작. 돌아올 주소는 브라우저 출처(`browser_origins`)만 받는다.
#[utoipa::path(
    post,
    path = "/v1/sign-in/idp",
    operation_id = "startSignInWithIdp",
    request_body = SignInStart,
    responses(
        (status = 200, description = "제공자의 로그인 주소: 브라우저를 auth_url 로 보낸다.", body = SignInStarted),
        (status = 403, description = "code refused: 회원 앱의 회원 조직 요청이 아니거나 회원 조직 사용자가 아니다(직원 사용자는 여기서 로그인하지 못한다)."),
        (status = 404, description = "code gone: 로그인 요청(auth request)이 없거나 끝났다. 처음부터 다시 시작한다."),
    )
)]
pub(crate) async fn start(
    State(state): State<AppState>,
    Json(body): Json<SignInStart>,
) -> Answer<Json<SignInStarted>> {
    let started = ready(&state)?
        .start(
            &body.auth_request,
            &body.idp_id,
            &body.success_url,
            &body.failure_url,
        )
        .await;
    let auth_url = answered(started)?;
    Ok(Json(SignInStarted { auth_url }))
}

/// 외부 로그인 끝: 연결된 회원으로, 없으면(가입이 열린 뒤에만) 번호만 가진 새 회원 로그인을 만들어 로그인한다. 제공자가 준 이름과 이메일은 쓰지 않는다.
#[utoipa::path(
    post,
    path = "/v1/sign-in/idp/finish",
    operation_id = "finishSignInWithIdp",
    request_body = SignInFinish,
    responses(
        (status = 200, description = "로그인 끝: 브라우저를 callback_url(앱의 callback, code 포함)로 보낸다.", body = SignInFinished),
        (status = 403, description = "code refused: 회원 앱의 회원 조직 요청이 아니거나 회원 조직 사용자가 아니다(직원 사용자는 여기서 로그인하지 못한다). code left: 탈퇴한 회원이다(로그인이 맞을 때만 말한다)."),
        (status = 404, description = "code gone: 로그인 요청(auth request)이 없거나 끝났다. 처음부터 다시 시작한다."),
        (status = 422, description = "code wrong: 외부 로그인을 확인하지 못했다."),
        (status = 503, description = "code not_open: 이 계정의 회원이 없고, 가입의 약관이 게시되고 본인인증이 이어지기 전이라 아직 만들지 않는다."),
    )
)]
pub(crate) async fn finish(
    State(state): State<AppState>,
    Json(body): Json<SignInFinish>,
) -> Answer<Json<SignInFinished>> {
    let joins = consent::sign_up_open(&state).await?;
    let signed_in = ready(&state)?
        .finish_idp(
            &body.auth_request,
            &body.intent_id,
            &body.intent_token,
            joins,
        )
        .await;
    Ok(Json(answered(signed_in)?))
}

#[cfg(test)]
mod tests {
    use super::{answered, Checked, Directory as _, Session, ZitadelDirectory};
    use axum::{extract::Path, http::StatusCode, response::IntoResponse as _, routing::post, Json};
    use serde_json::{json, Value};

    /// What a real Zitadel 4.23.2 (and 4.21.0) answered: the sentence is English, the id is the same in any language.
    #[tokio::test]
    async fn a_wrong_password_and_a_locked_member_are_told_apart_from_a_failure(
    ) -> anyhow::Result<()> {
        let refuse = |Json(body): Json<Value>| async move {
            let (id, message) = match body["checks"]["password"]["password"].as_str() {
                Some("wrong") => ("COMMAND-3M0fs", "Password is invalid"),
                Some("none") => ("COMMAND-3nJ4t", "User has not set a password"),
                Some("locked") => ("SESSION-Gj4ko", "Errors.User.NotActive"),
                _ => ("QUERY-0000", "something else"),
            };
            let answer = json!({ "message": format!("{message} ({id})"), "details": [{ "id": id, "message": message }] });
            (StatusCode::BAD_REQUEST, Json(answer))
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let app = axum::Router::new().route("/v2/sessions", post(refuse));
        tokio::spawn(async move { axum::serve(listener, app).await });
        let api = crate::zitadel::Api::new(url, "id.example.com".into(), "token".into())?;
        let zitadel = ZitadelDirectory::new(api);
        // Who has made no password yet is not told from who typed a wrong one.
        for password in ["wrong", "none"] {
            let wrong = zitadel.password_session("member", password).await?;
            assert!(matches!(wrong, Checked::Wrong));
        }
        let locked = zitadel.password_session("member", "locked").await?;
        assert!(matches!(locked, Checked::Locked));
        assert!(zitadel.password_session("member", "other").await.is_err());
        Ok(())
    }

    /// The ids are 4.23.2's (`internal/command/auth_request.go`, `internal/query/auth_request.go`).
    #[tokio::test]
    async fn a_request_over_already_an_unknown_refusal_and_no_answer_are_three_things(
    ) -> anyhow::Result<()> {
        let refuse = |Path(request): Path<String>| async move {
            let id = match request.as_str() {
                "handled" => "COMMAND-Sx208nt",
                "raced" => "COMMAND-SFwd2",
                "missing" => "COMMAND-jae5P",
                "unread" => "QUERY-Thee9",
                "failing" => return (StatusCode::BAD_GATEWAY, Json(Value::Null)),
                _ => "COMMAND-0000",
            };
            let answer = json!({ "message": "x", "details": [{ "id": id, "message": "x" }] });
            (StatusCode::BAD_REQUEST, Json(answer))
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let app =
            axum::Router::new().route("/v2/oidc/auth_requests/{request}", post(refuse).get(refuse));
        tokio::spawn(async move { axum::serve(listener, app).await });
        let zitadel = |url: String| -> anyhow::Result<ZitadelDirectory> {
            let api = crate::zitadel::Api::new(url, "id.example.com".into(), "token".into())?;
            Ok(ZitadelDirectory::new(api))
        };
        let answers = zitadel(url)?;
        let session = Session {
            id: "session".to_owned(),
            token: "synthetic".to_owned(),
        };
        for over in ["handled", "raced", "missing"] {
            assert_eq!(answers.callback(over, &session).await?, None, "{over}");
        }
        assert_eq!(answers.auth_request("unread").await?, None);

        let status = |asked: anyhow::Result<()>| {
            answered(asked.map(Ok)).map_or_else(
                |problem| problem.into_response().status(),
                |()| StatusCode::OK,
            )
        };
        let silent = zitadel("http://127.0.0.1:1".to_owned())?;
        for (asked, says) in [
            (
                answers.callback("other", &session).await,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                answers.callback("failing", &session).await,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                silent.callback("handled", &session).await,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ] {
            assert_eq!(status(asked.map(drop)), says);
        }
        let unknown = answers.auth_request("other").await.map(drop);
        assert_eq!(status(unknown), StatusCode::INTERNAL_SERVER_ERROR);
        Ok(())
    }
}
