//! The members' sign-in on the product's own screens finishes only a member app's request to the members'
//! organization, and only for a member: a staff user is refused whatever their password, a provider's new account
//! becomes a user of the members' organization, and a person is sent back only to the product's own pages.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use foundation_member_api::sign_in::{
    AuthRequest, Checked, Directory, Idp, Intent, Members, Session, SignIn, Turned,
};
use serde_json::{json, Value};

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
    async fn create_user(&self, organization: &str, request: Value) -> anyhow::Result<String> {
        assert_eq!(organization, MEMBERS);
        self.created
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request);
        Ok("user-new".to_owned())
    }
}

/// The sign-ins whose member left.
struct Leavers;

#[async_trait]
impl Members for Leavers {
    async fn left(&self, user: &str) -> anyhow::Result<bool> {
        Ok(user == "user-left")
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

fn fake() -> Fake {
    Fake {
        requests: HashMap::from([
            ("ours", request(APP, MEMBERS)),
            ("ours-too", request(APP, MEMBERS)),
            ("other-app", request("900000000000000011", MEMBERS)),
            ("staff-org", request(APP, STAFF)),
        ]),
        users: vec![
            ("trial", "user-trial", MEMBERS, "right-password"),
            ("locked", "user-locked", MEMBERS, "right-password"),
            ("left", "user-left", MEMBERS, "right-password"),
            ("owner", "user-staff", STAFF, "staff-password"),
        ],
        locked: vec!["user-locked"],
        intents: HashMap::from([
            (
                "linked",
                Intent {
                    user_id: Some("user-trial".to_owned()),
                    new_user: None,
                },
            ),
            (
                "left-linked",
                Intent {
                    user_id: Some("user-left".to_owned()),
                    new_user: None,
                },
            ),
            (
                "staff-linked",
                Intent {
                    user_id: Some("user-staff".to_owned()),
                    new_user: None,
                },
            ),
            (
                "new",
                Intent {
                    user_id: None,
                    new_user: Some(
                        json!({ "email": { "email": "new@example.invalid" }, "idpLinks": [{ "idpId": "idp-kakao" }] }),
                    ),
                },
            ),
            (
                "no-email",
                Intent {
                    user_id: None,
                    new_user: Some(json!({ "email": {} })),
                },
            ),
        ]),
        ..Fake::default()
    }
}

fn sign_in(directory: Arc<Fake>) -> SignIn {
    SignIn::new(
        directory,
        Arc::new(Leavers),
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
            .password("../users/1", "trial", "right-password")
            .await?,
        Err(Turned::Gone)
    );
    assert_eq!(
        sign_in
            .finish_idp("ours", "linked/../x", "intent-token")
            .await?,
        Err(Turned::Refused)
    );
    Ok(())
}

#[tokio::test]
async fn a_password_signs_a_member_in_and_only_a_member() -> anyhow::Result<()> {
    let sign_in = sign_in(Arc::new(fake()));
    assert!(matches!(
        sign_in.password("ours", "trial", "right-password").await?,
        Ok(url) if url.contains("session=session-user-trial")
    ));
    assert_eq!(
        sign_in.password("ours", "trial", "wrong").await?,
        Err(Turned::Wrong)
    );
    assert_eq!(
        sign_in.password("ours", "nobody", "right-password").await?,
        Err(Turned::Wrong)
    );
    assert_eq!(
        sign_in.password("ours", "locked", "right-password").await?,
        Err(Turned::Locked)
    );
    // A staff user is never found here, even with their own password.
    assert_eq!(
        sign_in.password("ours", "owner", "staff-password").await?,
        Err(Turned::Wrong)
    );
    // Another app's request, a request to another organization, a finished one.
    assert_eq!(
        sign_in
            .password("other-app", "trial", "right-password")
            .await?,
        Err(Turned::Refused)
    );
    assert_eq!(
        sign_in
            .password("staff-org", "trial", "right-password")
            .await?,
        Err(Turned::Refused)
    );
    assert_eq!(
        sign_in.password("gone", "trial", "right-password").await?,
        Err(Turned::Gone)
    );
    Ok(())
}

/// A name no one has rests as a member's does, and a right password waits with it.
#[tokio::test]
async fn a_name_tried_too_often_rests() -> anyhow::Result<()> {
    let sign_in = sign_in(Arc::new(fake()));
    for name in ["trial", "nobody"] {
        for _ in 0..10 {
            assert_eq!(
                sign_in.password("ours", name, "wrong").await?,
                Err(Turned::Wrong)
            );
        }
        assert_eq!(
            sign_in.password("ours", name, "right-password").await?,
            Err(Turned::Resting)
        );
    }
    assert_eq!(
        sign_in.password("ours", "left", "right-password").await?,
        Err(Turned::Left)
    );
    Ok(())
}

#[tokio::test]
async fn a_provider_signs_in_its_member_or_makes_one_and_never_a_staff_user() -> anyhow::Result<()>
{
    let directory = Arc::new(fake());
    let sign_in = sign_in(directory.clone());
    assert!(matches!(
        sign_in.finish_idp("ours", "linked", "intent-token").await?,
        Ok(url) if url.contains("session=session-user-trial")
    ));
    assert_eq!(
        sign_in
            .finish_idp("ours", "staff-linked", "intent-token")
            .await?,
        Err(Turned::Refused)
    );
    assert_eq!(
        sign_in
            .finish_idp("ours", "linked", "another-token")
            .await?,
        Err(Turned::Refused)
    );
    assert!(sign_in
        .finish_idp("ours-too", "new", "intent-token")
        .await?
        .is_ok());
    let created = directory
        .created
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0]["organization"], json!({ "orgId": MEMBERS }));
    assert_eq!(
        sign_in
            .finish_idp("ours", "no-email", "intent-token")
            .await?,
        Err(Turned::NeedsEmail)
    );
    assert_eq!(
        sign_in
            .finish_idp("staff-org", "linked", "intent-token")
            .await?,
        Err(Turned::Refused)
    );
    Ok(())
}

/// The form sent twice: the second is told to start again, not that the server is out of reach.
#[tokio::test]
async fn a_request_finished_once_is_gone_the_second_time() -> anyhow::Result<()> {
    let by_password = sign_in(Arc::new(fake()));
    let ask = || by_password.password("ours", "trial", "right-password");
    assert!(ask().await?.is_ok());
    assert_eq!(ask().await?, Err(Turned::Gone));
    let by_provider = sign_in(Arc::new(fake()));
    let ask = || by_provider.finish_idp("ours", "linked", "intent-token");
    assert!(ask().await?.is_ok());
    assert_eq!(ask().await?, Err(Turned::Gone));
    Ok(())
}

#[tokio::test]
async fn a_member_who_left_is_told_so_once_the_sign_in_is_proved_theirs() -> anyhow::Result<()> {
    let sign_in = sign_in(Arc::new(fake()));
    assert_eq!(
        sign_in.password("ours", "left", "right-password").await?,
        Err(Turned::Left)
    );
    assert_eq!(
        sign_in
            .finish_idp("ours", "left-linked", "intent-token")
            .await?,
        Err(Turned::Left)
    );
    // Whoever knows only the name learns nothing.
    assert_eq!(
        sign_in.password("ours", "left", "wrong").await?,
        Err(Turned::Wrong)
    );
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
    assert_eq!(sign_in.options("staff-org").await?, Err(Turned::Refused));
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
            .await?,
        Err(Turned::Refused)
    );
    assert_eq!(
        sign_in.start("ours", "idp-staff", back.0, back.1).await?,
        Err(Turned::Refused)
    );
    assert_eq!(
        sign_in.start("gone", "idp-kakao", back.0, back.1).await?,
        Err(Turned::Gone)
    );
    Ok(())
}
