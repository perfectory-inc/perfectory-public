//! The members' sign-in on the product's own screens finishes only a member app's request to the members'
//! organization, and only for a member: a staff user is refused whatever their password, a provider's new account
//! becomes a user of the members' organization, and a person is sent back only to the product's own pages.

mod shared;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use foundation_member_api::sign_in::{
    AuthRequest, Checked, Directory, Emails, Idp, Intent, Records, Session, SignIn, Turned,
};
use serde_json::{json, Value};
use shared::service::TestVault;

const MEMBERS: &str = "900000000000000001";
const STAFF: &str = "900000000000000002";
const APP: &str = "900000000000000010";

/// A directory of synthetic users and requests.
#[derive(Default)]
struct Fake {
    requests: HashMap<&'static str, AuthRequest>,
    /// name → (user id, organization, password)
    users: Vec<(&'static str, &'static str, &'static str, &'static str)>,
    locked: Vec<&'static str>,
    intents: HashMap<&'static str, Intent>,
    created: Mutex<Vec<Value>>,
    finished: Mutex<Vec<String>>,
    recorded: Mutex<Vec<String>>,
    /// The wrong passwords of each count.
    wrong: Mutex<BTreeMap<Vec<u8>, u32>>,
}

impl Fake {
    /// Changes what `counted` holds by `change`.
    fn count(&self, counted: &[u8], change: impl FnOnce(&mut u32)) {
        change(
            self.wrong
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(counted.to_vec())
                .or_default(),
        );
    }
    fn recorded(&self) -> Vec<String> {
        self.recorded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The store refuses the record of `user-another`.
#[async_trait]
impl Records for Fake {
    async fn signed_in(&self, user: &str) -> anyhow::Result<()> {
        anyhow::ensure!(user != "user-another", "the store is out of reach");
        self.recorded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(user.to_owned());
        Ok(())
    }
    async fn password_set_at(&self, _: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }
    async fn tried(&self, counted: &[u8], _: i32) -> anyhow::Result<Result<(), Turned>> {
        self.count(counted, |wrong| *wrong += 1);
        Ok(Ok(()))
    }
    async fn not_wrong(&self, counted: &[u8]) -> anyhow::Result<()> {
        self.count(counted, |wrong| *wrong -= 1);
        Ok(())
    }
}

/// The member who confirmed `trial@example.com`.
struct Confirmed;

#[async_trait]
impl Emails for Confirmed {
    async fn sign_in_of(&self, email: &str) -> anyhow::Result<Option<String>> {
        Ok((email.to_lowercase() == "trial@example.com").then(|| "user-trial".to_owned()))
    }
}

#[async_trait]
impl Directory for Fake {
    async fn auth_request(&self, id: &str) -> anyhow::Result<Option<AuthRequest>> {
        Ok(self.requests.get(id).cloned())
    }
    async fn user_organization(&self, user: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .users
            .iter()
            .find(|(_, id, _, _)| *id == user)
            .map(|(_, _, org, _)| (*org).to_owned()))
    }
    async fn user_by_name(&self, organization: &str, name: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .users
            .iter()
            .find(|(found, _, org, _)| *found == name && *org == organization)
            .map(|(_, id, _, _)| (*id).to_owned()))
    }
    async fn password_session(&self, user: &str, password: &str) -> anyhow::Result<Checked> {
        if self.locked.contains(&user) {
            return Ok(Checked::Locked);
        }
        let right = self
            .users
            .iter()
            .any(|(_, id, _, kept)| *id == user && *kept == password);
        Ok(if right {
            Checked::Session(Session {
                id: format!("session-{user}"),
                token: "synthetic".to_owned(),
            })
        } else {
            Checked::Wrong
        })
    }
    async fn intent_session(
        &self,
        user: &str,
        _intent: &str,
        _token: &str,
    ) -> anyhow::Result<Checked> {
        Ok(Checked::Session(Session {
            id: format!("session-{user}"),
            token: "synthetic".to_owned(),
        }))
    }
    async fn callback(&self, request: &str, session: &Session) -> anyhow::Result<Option<String>> {
        let mut finished = self.finished.lock().unwrap_or_else(PoisonError::into_inner);
        if finished.iter().any(|over| over == request) {
            return Ok(None);
        }
        finished.push(request.to_owned());
        drop(finished);
        Ok(Some(format!(
            "https://app.example.invalid/api/auth/callback?request={request}&session={}",
            session.id
        )))
    }
    async fn active_idps(&self, organization: &str) -> anyhow::Result<Vec<Idp>> {
        assert_eq!(organization, MEMBERS, "the members' providers alone");
        Ok(vec![Idp {
            id: "idp-kakao".to_owned(),
            name: "kakao".to_owned(),
        }])
    }
    async fn start_intent(
        &self,
        idp: &str,
        _success: &str,
        _failure: &str,
    ) -> anyhow::Result<String> {
        Ok(format!(
            "https://provider.example.invalid/authorize?idp={idp}"
        ))
    }
    async fn retrieve_intent(&self, intent: &str, token: &str) -> anyhow::Result<Option<Intent>> {
        Ok((token == "intent-token")
            .then(|| self.intents.get(intent).cloned())
            .flatten())
    }
    async fn set_password(&self, _user: &str, _password: &str) -> anyhow::Result<bool> {
        anyhow::bail!("no password is made here")
    }
    async fn create_user(&self, request: Value) -> anyhow::Result<String> {
        self.created
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request);
        Ok("user-new".to_owned())
    }
}

fn request(client: &str, organization: &str) -> AuthRequest {
    AuthRequest {
        client_id: client.to_owned(),
        scope: vec![
            "openid".to_owned(),
            format!("urn:zitadel:iam:org:id:{organization}"),
        ],
    }
}

fn intent(user_id: Option<&str>) -> Intent {
    Intent {
        user_id: user_id.map(str::to_owned),
        idp: "idp-kakao".to_owned(),
        account: "synthetic-account".to_owned(),
    }
}

fn fake() -> Fake {
    Fake {
        requests: HashMap::from([
            ("ours", request(APP, MEMBERS)),
            ("ours-too", request(APP, MEMBERS)),
            ("ours-three", request(APP, MEMBERS)),
            ("other-app", request("900000000000000011", MEMBERS)),
            ("staff-org", request(APP, STAFF)),
        ]),
        users: vec![
            ("trial", "user-trial", MEMBERS, "right-password"),
            ("locked", "user-locked", MEMBERS, "right-password"),
            ("another", "user-another", MEMBERS, "right-password"),
            ("owner", "user-staff", STAFF, "staff-password"),
        ],
        locked: vec!["user-locked"],
        intents: HashMap::from([
            ("linked", intent(Some("user-trial"))),
            ("staff-linked", intent(Some("user-staff"))),
            ("new", intent(None)),
        ]),
        ..Fake::default()
    }
}

fn sign_in(directory: Arc<Fake>) -> SignIn {
    SignIn::new(
        directory.clone(),
        Arc::new(Confirmed),
        directory,
        Arc::new(TestVault),
        MEMBERS.to_owned(),
        vec![APP.to_owned()],
        vec!["https://app.example.invalid".to_owned()],
    )
}

#[tokio::test]
async fn no_id_reaches_another_path() -> anyhow::Result<()> {
    let sign_in = sign_in(Arc::new(fake()));
    // An id with a path's characters is never sent to Zitadel: the request is gone, the intent refused.
    assert_eq!(
        sign_in
            .password("../users/1", "trial", "right-password", None)
            .await?
            .err(),
        Some(Turned::Gone)
    );
    assert_eq!(
        sign_in
            .finish_idp("ours", "linked/../x", "intent-token", true)
            .await?
            .err(),
        Some(Turned::Refused)
    );
    Ok(())
}

#[tokio::test]
async fn a_password_signs_a_member_in_and_only_a_member() -> anyhow::Result<()> {
    let directory = Arc::new(fake());
    let sign_in = sign_in(directory.clone());
    assert!(matches!(
        sign_in.password("ours", "trial", "right-password", None).await?,
        Ok(done) if done.callback_url.contains("session=session-user-trial")
    ));
    assert_eq!(
        sign_in
            .password("ours", "trial", "wrong", None)
            .await?
            .err(),
        Some(Turned::Wrong)
    );
    assert_eq!(
        sign_in
            .password("ours", "nobody", "right-password", None)
            .await?
            .err(),
        Some(Turned::Wrong)
    );
    assert_eq!(
        sign_in
            .password("ours", "locked", "right-password", None)
            .await?
            .err(),
        Some(Turned::Locked)
    );
    // A staff user is never found here, even with their own password.
    assert_eq!(
        sign_in
            .password("ours", "owner", "staff-password", None)
            .await?
            .err(),
        Some(Turned::Wrong)
    );
    // Another app's request, a request to another organization, a finished one.
    assert_eq!(
        sign_in
            .password("other-app", "trial", "right-password", None)
            .await?
            .err(),
        Some(Turned::Refused)
    );
    assert_eq!(
        sign_in
            .password("staff-org", "trial", "right-password", None)
            .await?
            .err(),
        Some(Turned::Refused)
    );
    assert_eq!(
        sign_in
            .password("gone", "trial", "right-password", None)
            .await?
            .err(),
        Some(Turned::Gone)
    );
    assert_eq!(directory.recorded(), ["user-trial"], "who signed in alone");
    Ok(())
}

/// Zitadel is asked for the number; an e-mail no one has is answered as a wrong password.
#[tokio::test]
async fn an_email_signs_in_the_member_who_confirmed_it() -> anyhow::Result<()> {
    let sign_in = sign_in(Arc::new(fake()));
    assert!(matches!(
        sign_in.password("ours", "Trial@example.com", "right-password", None).await?,
        Ok(done) if done.callback_url.contains("session=session-user-trial")
    ));
    for (email, password) in [
        ("trial@example.com", "wrong"),
        ("nobody@example.com", "right-password"),
    ] {
        assert_eq!(
            sign_in
                .password("ours-too", email, password, None)
                .await?
                .err(),
            Some(Turned::Wrong)
        );
    }
    Ok(())
}

/// Every browser no one came in by counts for the name typed, a member's or not; the member's own has its count, which
/// no other's value and no made-up one is. A sign-in the store does not record is one still.
#[tokio::test]
async fn a_browser_a_member_came_in_by_has_a_count_of_its_own() -> anyhow::Result<()> {
    let directory = Arc::new(fake());
    let sign_in = sign_in(directory.clone());
    let came_in = |request: &'static str, name: &'static str| {
        let sign_in = &sign_in;
        async move {
            let done = sign_in
                .password(request, name, "right-password", None)
                .await?;
            done.map(|done| done.known_browser)
                .map_err(|turned| anyhow::anyhow!("{turned:?}"))
        }
    };
    let theirs = came_in("ours", "trial").await?;
    let another = came_in("ours-too", "another").await?;
    let made_up = format!("{theirs}x");
    for (name, known) in [
        ("trial", None),
        (" Trial@example.com", None),
        ("trial@example.com", Some(another.as_str())),
        ("trial@example.com", Some(made_up.as_str())),
        ("trial@example.com", Some(theirs.as_str())),
        ("trial", Some(theirs.as_str())),
        ("nobody", None),
        ("nobody", Some(theirs.as_str())),
    ] {
        let turned = sign_in.password("ours-three", name, "wrong", known).await?;
        assert_eq!(turned.err(), Some(Turned::Wrong));
    }
    // One too long is no one's, and is not counted.
    let long = "x".repeat(255);
    let turned = sign_in.password("ours-three", &long, "wrong", None).await?;
    assert_eq!(turned.err(), Some(Turned::Wrong));

    let mut wrong: Vec<u32> = directory
        .wrong
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .copied()
        .collect();
    wrong.sort_unstable();
    // `another` was right at once; `trial` once by its name; its own browser and `nobody` twice; its e-mail thrice.
    assert_eq!(wrong, [0, 1, 2, 2, 3]);
    Ok(())
}

#[tokio::test]
async fn a_provider_signs_in_its_member_or_makes_one_and_never_a_staff_user() -> anyhow::Result<()>
{
    let directory = Arc::new(fake());
    let sign_in = sign_in(directory.clone());
    assert!(matches!(
        sign_in.finish_idp("ours", "linked", "intent-token", true).await?,
        Ok(done) if done.callback_url.contains("session=session-user-trial")
    ));
    assert_eq!(
        sign_in
            .finish_idp("ours", "staff-linked", "intent-token", true)
            .await?
            .err(),
        Some(Turned::Refused)
    );
    assert_eq!(
        sign_in
            .finish_idp("ours", "linked", "another-token", true)
            .await?
            .err(),
        Some(Turned::Refused)
    );
    // Before the sign-up is open a member still signs in, and no one new is made.
    assert!(sign_in
        .finish_idp("ours-three", "linked", "intent-token", false)
        .await?
        .is_ok());
    assert_eq!(
        sign_in
            .finish_idp("ours-too", "new", "intent-token", false)
            .await?
            .err(),
        Some(Turned::NotOpen)
    );
    assert!(sign_in
        .finish_idp("ours-too", "new", "intent-token", true)
        .await?
        .is_ok());
    assert_eq!(
        directory.recorded(),
        ["user-trial", "user-trial", "user-new"]
    );
    let created = directory
        .created
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(created.len(), 1);
    // A number and the account it stands for: nothing the provider said of the person.
    let id = created[0]["userId"].as_str().unwrap_or_default();
    assert!(id.len() > 30 && id.bytes().all(|byte| byte.is_ascii_digit()));
    assert_eq!(
        created[0],
        json!({
            "userId": id,
            "username": id,
            "organization": { "orgId": MEMBERS },
            "profile": { "givenName": "회원", "familyName": "회원", "displayName": "회원" },
            "email": { "email": format!("{id}@no-email.invalid"), "returnCode": {} },
            "idpLinks": [{ "idpId": "idp-kakao", "userId": "synthetic-account", "userName": id }],
        })
    );
    assert_eq!(
        sign_in
            .finish_idp("staff-org", "linked", "intent-token", true)
            .await?
            .err(),
        Some(Turned::Refused)
    );
    Ok(())
}

/// The form sent twice: the second is told to start again, not that the server is out of reach.
#[tokio::test]
async fn a_request_finished_once_is_gone_the_second_time() -> anyhow::Result<()> {
    let by_password = sign_in(Arc::new(fake()));
    let ask = || by_password.password("ours", "trial", "right-password", None);
    assert!(ask().await?.is_ok());
    assert_eq!(ask().await?.err(), Some(Turned::Gone));
    let by_provider = sign_in(Arc::new(fake()));
    let ask = || by_provider.finish_idp("ours", "linked", "intent-token", true);
    assert!(ask().await?.is_ok());
    assert_eq!(ask().await?.err(), Some(Turned::Gone));
    Ok(())
}

#[tokio::test]
async fn a_provider_is_started_only_for_the_members_and_back_to_our_pages() -> anyhow::Result<()> {
    let sign_in = sign_in(Arc::new(fake()));
    let back = (
        "https://app.example.invalid/login/idp/done",
        "https://app.example.invalid/login/idp/failed",
    );
    assert_eq!(
        sign_in.options("ours").await?,
        Ok(vec![Idp {
            id: "idp-kakao".to_owned(),
            name: "kakao".to_owned()
        }])
    );
    assert_eq!(
        sign_in.options("staff-org").await?.err(),
        Some(Turned::Refused)
    );
    assert!(sign_in
        .start("ours", "idp-kakao", back.0, back.1)
        .await?
        .is_ok());
    assert_eq!(
        sign_in
            .start(
                "ours",
                "idp-kakao",
                "https://elsewhere.example.invalid/x",
                back.1
            )
            .await?
            .err(),
        Some(Turned::Refused)
    );
    assert_eq!(
        sign_in
            .start("ours", "idp-staff", back.0, back.1)
            .await?
            .err(),
        Some(Turned::Refused)
    );
    assert_eq!(
        sign_in
            .start("gone", "idp-kakao", back.0, back.1)
            .await?
            .err(),
        Some(Turned::Gone)
    );
    Ok(())
}
