//! An account from outside a sign-in, on the migrated store: the identity verification finds the member or makes one, and
//! its proof sets the e-mail and the password they sign in by.

mod shared;

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_member_api::{
    email::StoredEmails,
    identity::{IdentityError, IdentityVerifier, Started, VerifiedPerson},
    sign_in::{SignIn, ZitadelDirectory},
    zitadel::Api,
    AppState,
};
use serde_json::{json, Value};
use shared::{
    rows,
    service::{left, member, person, verified_as, Rig, GONGZZANG_SECRET, ORGANIZATION},
    MemoryLedger,
};
use wiremock::{
    matchers::{body_partial_json, method, path},
    Mock, MockServer, ResponseTemplate,
};

const START: &str = "/v1/sign-in/identity";
const FINISH: &str = "/v1/sign-in/identity/finish";
const SET: &str = "/v1/sign-in/password/new";

/// The browser that verifies here, and another.
const MINE: &str = "a synthetic browser's value, mine";
const ANOTHER: &str = "a synthetic browser's value, another's";

/// An agency whose handle is who started the verification, and whose window's id is the CI of the person it names. It
/// counts the tokens it was given.
#[derive(Default)]
struct Agency(AtomicUsize);

#[async_trait]
impl IdentityVerifier for Agency {
    async fn start(&self, subject: &str, _: &str) -> Result<Started, IdentityError> {
        Ok(Started {
            auth_url: "https://agency.example.invalid".to_owned(),
            handle: subject.to_owned(),
        })
    }
    async fn verify(&self, subject: &str, token: &str) -> Result<VerifiedPerson, IdentityError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        match token.split_once('.') {
            Some((handle, ci)) if handle == subject => Ok(person(ci, "합성 본인")),
            _ => Err(IdentityError::Refused),
        }
    }
}

/// The status and the problem's code of an answer.
fn told(answer: &(u16, Value)) -> (u16, &str) {
    (answer.0, answer.1["code"].as_str().unwrap_or_default())
}

/// A password the members' rule takes.
const RIGHT: &str = "hapseong 99";
/// One the rule takes and Zitadel does not.
const REFUSED: &str = "hapseong 98";

/// Zitadel as a sign-in, a new user and a new password reach it: the new user is `sub-new`, with the password [`RIGHT`].
async fn zitadel() -> MockServer {
    let server = MockServer::start().await;
    let refused =
        |id: &str| ResponseTemplate::new(400).set_body_json(json!({ "details": [{ "id": id }] }));
    let said = |body: Value| ResponseTemplate::new(200).set_body_json(body);
    let scope = format!("urn:zitadel:iam:org:id:{ORGANIZATION}");
    let mocks = [
        Mock::given(method("POST"))
            .and(path("/v2/users/human"))
            .and(body_partial_json(
                json!({ "organization": { "orgId": ORGANIZATION } }),
            ))
            .respond_with(said(json!({ "userId": "sub-new" })))
            .expect(0..=1),
        Mock::given(method("GET"))
            .and(path("/v2/oidc/auth_requests/ours"))
            .respond_with(said(
                json!({ "authRequest": { "clientId": "app", "scope": [scope] } }),
            )),
        Mock::given(method("GET"))
            .and(path("/v2/users/sub-new"))
            .respond_with(said(
                json!({ "user": { "details": { "resourceOwner": ORGANIZATION } } }),
            )),
        Mock::given(method("POST"))
            .and(path("/v2/users/sub-new/password"))
            .and(body_partial_json(
                json!({ "newPassword": { "password": REFUSED } }),
            ))
            .respond_with(refused("DOMAIN-HuJf6")),
        Mock::given(method("POST"))
            .and(path("/v2/users/sub-new/password"))
            .respond_with(said(json!({}))),
        Mock::given(method("POST"))
            .and(path("/v2/sessions"))
            .and(body_partial_json(json!({
                "checks": { "user": { "userId": "sub-new" }, "password": { "password": RIGHT } },
            })))
            .respond_with(said(
                json!({ "sessionId": "session", "sessionToken": "synthetic" }),
            )),
        Mock::given(method("POST"))
            .and(path("/v2/sessions"))
            .respond_with(refused("COMMAND-3M0fs")),
        Mock::given(method("POST"))
            .and(path("/v2/oidc/auth_requests/ours"))
            .respond_with(said(
                json!({ "callbackUrl": "https://app.example.invalid/back" }),
            )),
    ];
    for mock in mocks {
        mock.mount(&server).await;
    }
    server
}

/// The members' sign-in through `zitadel`, by the store of `state`.
fn sign_in(state: &AppState, zitadel: &MockServer) -> TestResult<SignIn> {
    let api = Api::new(
        zitadel.uri(),
        "id.example.invalid".into(),
        "synthetic".into(),
    )?;
    Ok(SignIn::new(
        Arc::new(ZitadelDirectory::new(api)),
        Arc::new(StoredEmails {
            pool: state.pool.clone(),
            vault: state.vault.clone(),
        }),
        Arc::new(state.pool.clone()),
        state.vault.clone(),
        ORGANIZATION.into(),
        vec!["app".into()],
        Vec::new(),
    ))
}

/// The service with an agency and `zitadel`.
async fn rig(admin: sqlx::PgPool, zitadel: &MockServer) -> TestResult<Rig> {
    Rig::new(admin, |state| {
        state.identity = Some(Arc::new(Agency::default()));
        state.ledger = Arc::new(MemoryLedger::default());
        state.sign_in = sign_in(state, zitadel).ok().map(Arc::new);
    })
    .await
}

/// The terms a sign-up needs, in force.
fn terms() -> Value {
    let version = |id: &str, kind: &str| {
        json!({ "terms_id": id, "kind": kind, "title": "합성 판", "effective_from": "2001-01-01", "major": true,
            "body": "합성 전문", "recipients": [], "refusal_right": "", "refusal_consequence": "" })
    };
    json!([
        version("tos-now", "terms_of_service"),
        version("privacy-now", "privacy_policy")
    ])
}

/// What `MINE` sends to finish the verification of the person whose CI is `ci`, agreeing to `consents` when it joins.
fn finish(ci: &str, consents: Option<&[&str]>) -> Value {
    json!({ "browser": MINE, "identity_token": format!("browser:{MINE}.{ci}"), "consents": consents })
}

/// No account is made by a provider before the terms are published and an identity can be verified; a member whose account
/// it is signs in all along.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_provider_makes_no_one_new_before_the_sign_up_is_open() -> TestResult {
    run_in_production_database("member_provider_waits", |admin| async move {
        let zitadel = zitadel().await;
        for (intent, user) in [("new", ""), ("linked", "sub-new")] {
            let known = json!({ "userId": user, "idpInformation": { "idpId": "idp", "userId": "synthetic-account" } });
            Mock::given(method("POST"))
                .and(path(format!("/v2/idp_intents/{intent}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(known))
                .mount(&zitadel)
                .await;
        }
        Mock::given(method("POST"))
            .and(path("/v2/sessions"))
            .and(body_partial_json(json!({
                "checks": { "user": { "userId": "sub-new" }, "idpIntent": { "idpIntentToken": "synthetic" } },
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({ "sessionId": "session", "sessionToken": "synthetic" }),
            ))
            .with_priority(1)
            .mount(&zitadel)
            .await;
        let open = rig(admin.clone(), &zitadel).await?;
        let no_agency = Rig::new(admin, |state| state.sign_in = sign_in(state, &zitadel).ok().map(Arc::new)).await?;
        let enter = |intent: &str| json!({ "auth_request": "ours", "intent_id": intent, "intent_token": "synthetic" });
        let finished = "/v1/sign-in/idp/finish";
        for (rig, publish, wanted) in [
            (&open, false, (503, "not_open")),
            (&no_agency, true, (503, "not_open")),
            (&open, false, (200, "")),
        ] {
            if publish {
                rows::publish(&rig.admin, &terms()).await?;
            }
            assert_eq!(rig.post(GONGZZANG_SECRET, finished, enter("linked")).await?.0, 200);
            assert_eq!(told(&rig.post(GONGZZANG_SECRET, finished, enter("new")).await?), wanted);
            let asked = zitadel.received_requests().await.unwrap_or_default();
            let made = asked.iter().filter(|one| one.url.path() == "/v2/users/human").count();
            assert_eq!(made, usize::from(wanted.0 == 200));
        }
        Ok(())
    })
    .await
}

/// A token is good once, so it is not given to the agency while its answer could not be kept.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_verification_is_not_used_up_while_the_store_does_not_answer() -> TestResult {
    run_in_production_database("member_verify_kept", |admin| async move {
        let agency = Arc::new(Agency::default());
        let rig = Rig::new(admin, |state| state.identity = Some(agency.clone())).await?;
        let asked = || rig.post(GONGZZANG_SECRET, FINISH, finish("ci-new", None));
        assert_eq!(told(&asked().await?), (404, "not_a_member"));
        assert_eq!(agency.0.load(Ordering::Relaxed), 1);
        rig.state.pool.close().await;
        assert!(asked().await?.0 >= 500);
        assert_eq!(agency.0.load(Ordering::Relaxed), 1);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_person_joins_by_a_verification_and_signs_in_by_the_email_they_set() -> TestResult {
    run_in_production_database("member_account_join", |admin| async move {
        let zitadel = zitadel().await;
        let rig = rig(admin, &zitadel).await?;
        let web = GONGZZANG_SECRET;
        rows::publish(&rig.admin, &terms()).await?;
        let holder = member(&rig.admin, "sub-other", "합성 다른 회원").await?;
        sqlx::query("UPDATE member.member SET sign_in_email = 'lookup:taken@example.com' WHERE member_id = $1")
            .bind(holder)
            .execute(&rig.admin)
            .await?;

        let window = json!({ "browser": MINE, "return_url": "https://app.example.invalid/back" });
        let (status, started) = rig.post(web, START, window).await?;
        assert_eq!((status, started["handle"].is_string()), (201, true));
        // No member of ours, and no one is made one who did not agree to the terms.
        let agreed: &[&str] = &["tos-now", "privacy-now"];
        for (sent, wanted) in [
            (finish("ci-new", None), (404, "not_a_member")),
            (finish("ci-new", Some(&["tos-now"])), (403, "consent_required")),
            (json!({ "browser": ANOTHER, "identity_token": format!("browser:{MINE}.ci-new"), "consents": agreed }), (422, "identity_refused")),
        ] {
            assert_eq!(told(&rig.post(web, FINISH, sent).await?), wanted);
        }
        let (status, joined) = rig.post(web, FINISH, finish("ci-new", Some(agreed))).await?;
        assert_eq!((status, &joined["email"]), (200, &Value::Null));

        let set = |browser: &str, email: &str, password: &str| {
            json!({ "browser": browser, "proof": joined["proof"], "email": email, "password": password })
        };
        // What is refused leaves the proof; another browser has none.
        for (sent, wanted) in [
            (set(ANOTHER, "new@example.com", RIGHT), (422, "identity_refused")),
            (set(MINE, "no address", RIGHT), (422, "email_invalid")),
            (set(MINE, "Taken@example.com", RIGHT), (409, "email_taken")),
            (set(MINE, "New@example.com", "hapseong"), (422, "password_weak")),
            (set(MINE, "New@example.com", "QWER1234"), (422, "password_common")),
            // Their e-mail stands already: only the password is left to put right.
            (set(MINE, "New@example.com", REFUSED), (422, "password_weak")),
        ] {
            assert_eq!(told(&rig.post(web, SET, sent).await?), wanted);
        }
        let done = rig.post(web, SET, set(MINE, "new@example.com", RIGHT)).await?;
        assert_eq!((done.0, &done.1["sub"]), (200, &json!("sub-new")));

        let (_, me) = rig.get(&rig.member("sub-new")?, "/v1/me").await?;
        assert_eq!(
            (&me["contact"]["email"], &me["contact"]["name"]),
            (&json!("New@example.com"), &json!("합성 본인"))
        );
        let enter = |email: &str, password: &str| json!({ "auth_request": "ours", "login_name": email, "password": password });
        let password = "/v1/sign-in/password";
        let (status, answer) = rig.post(web, password, enter("new@example.com", RIGHT)).await?;
        assert_eq!((status, answer["callback_url"].is_string()), (200, true));
        // An e-mail no member has is told in the answer of a wrong password, and no sooner.
        let too_long = "x".repeat(201);
        for (email, typed) in [
            ("new@example.com", "wrong"),
            ("new@example.com", too_long.as_str()),
            ("no-one@example.com", RIGHT),
        ] {
            let asked = Instant::now();
            assert_eq!(told(&rig.post(web, password, enter(email, typed)).await?), (422, "wrong"));
            assert!(asked.elapsed() >= Duration::from_secs(1));
        }
        // The one sign-in of these is recorded, and the sign-out the web tells of.
        let out = |sub: &str| rig.post(web, "/v1/sign-out", json!({ "sub": sub }));
        assert_eq!(out("sub-new").await?.0, 204);
        assert_eq!(told(&out("sub/new").await?), (403, "refused"));
        let recorded: Vec<(String, String)> =
            sqlx::query_as("SELECT kind, zitadel_sub FROM member.access_record ORDER BY recorded_at")
                .fetch_all(&rig.admin)
                .await?;
        let of = |kind: &str| (kind.to_owned(), "sub-new".to_owned());
        assert_eq!(recorded, [of("login"), of("logout")]);
        // The same person again, joining or not, is the member they are; no second Zitadel user is made (`zitadel`).
        for consents in [None, Some(agreed)] {
            let (_, found) = rig.post(web, FINISH, finish("ci-new", consents)).await?;
            assert_eq!(found["email"], "New@example.com");
        }
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn wrong_passwords_rest_a_name_and_not_the_browser_its_member_came_in_by() -> TestResult {
    run_in_production_database("member_wrong_passwords", |admin| async move {
        let zitadel = zitadel().await;
        let rig = rig(admin, &zitadel).await?;
        let web = GONGZZANG_SECRET;
        rows::publish(&rig.admin, &terms()).await?;
        let agreed: &[&str] = &["tos-now", "privacy-now"];
        let (_, joined) = rig.post(web, FINISH, finish("ci-new", Some(agreed))).await?;
        let set = json!({ "browser": MINE, "proof": joined["proof"], "email": "new@example.com", "password": RIGHT });
        let (_, before) = rig.post(web, SET, set.clone()).await?;
        let (status, done) = rig.post(web, SET, set).await?;
        assert_eq!(status, 200);
        // Who set a password is known by it, and stays known by what the sign-in gives.
        let set_here = done["known_browser"].clone();
        let enter = |name: &str, password: &str, known: &Value| {
            let typed = json!({ "auth_request": "ours", "login_name": name, "password": password, "known_browser": known });
            rig.post(web, "/v1/sign-in/password", typed)
        };
        let (status, answer) = enter("new@example.com", RIGHT, &set_here).await?;
        let known = &answer["known_browser"];
        assert_eq!((status, known.is_string()), (200, true));

        // The counts of the member's own browser are at none: who was right is not counted.
        for (minute, day, wanted) in [
            (10, 10, (429, "resting")),
            (0, 100, (429, "resting_today")),
        ] {
            for name in ["new@example.com", "no-one@example.com"] {
                assert_eq!(told(&enter(name, "wrong", &Value::Null).await?), (422, "wrong"));
            }
            sqlx::query("UPDATE member.password_try SET in_minute = $1, in_day = $2 WHERE in_day > 0")
                .bind(minute)
                .bind(day)
                .execute(&rig.admin)
                .await?;
            // A browser known before the last new password is known no more.
            for (name, browser) in [
                ("New@example.com", &Value::Null),
                ("New@example.com", &before["known_browser"]),
                ("no-one@example.com", &set_here),
            ] {
                assert_eq!(told(&enter(name, RIGHT, browser).await?), wanted, "{name}");
            }
            for browser in [&set_here, known] {
                assert_eq!(enter("new@example.com", RIGHT, browser).await?.0, 200);
            }
            // Its minute or its day over, the name is counted from the start.
            sqlx::query("UPDATE member.password_try SET minute_from = minute_from - interval '1 day', day_from = day_from - interval '1 day'")
                .execute(&rig.admin)
                .await?;
            assert_eq!(enter("new@example.com", RIGHT, &Value::Null).await?.0, 200);
        }
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_who_forgot_is_found_and_a_proof_is_good_for_ten_minutes_as_it_was_made(
) -> TestResult {
    run_in_production_database("member_account_forgot", |admin| async move {
        let zitadel = zitadel().await;
        let rig = rig(admin, &zitadel).await?;
        let web = GONGZZANG_SECRET;
        // As the import brings one: a CI, and no name a verification gave.
        let imported = member(&rig.admin, "sub-new", "옛 이름").await?;
        verified_as(&rig.admin, imported, "ci-old", None).await?;
        let (status, found) = rig.post(web, FINISH, finish("ci-old", None)).await?;
        assert_eq!((status, &found["email"]), (200, &json!("member@example.com")));
        let (_, me) = rig.get(&rig.member("sub-new")?, "/v1/me").await?;
        assert_eq!(me["contact"]["name"], "합성 본인", "what the verification gave is kept");

        let proof = found["proof"].as_str().ok_or("no proof")?;
        let parts: Vec<&str> = proof.split('.').collect();
        let [of, until, word] = parts[..] else {
            return Err("a proof is three parts".into());
        };
        let until: i64 = until.parse()?;
        let other = uuid::Uuid::now_v7();
        let over = format!("proof:{imported} 1 {MINE}");
        let over = base64_url(over.as_bytes());
        for forged in [
            format!("{other}.{until}.{word}"),
            format!("{of}.{}.{word}", until + 1),
            format!("{of}.1.{over}"),
            format!("{of}.{until}"),
            String::new(),
        ] {
            let sent = json!({ "browser": MINE, "proof": forged, "email": "member@example.com", "password": RIGHT });
            assert_eq!(told(&rig.post(web, SET, sent).await?), (422, "identity_refused"));
        }
        let sent = json!({ "browser": MINE, "proof": proof, "email": "member@example.com", "password": RIGHT });
        assert_eq!(rig.post(web, SET, sent).await?.0, 200);

        // Who left is found too, and stays so: coming back is theirs to choose once signed in.
        left(&rig.admin, imported).await?;
        assert_eq!(rig.post(web, FINISH, finish("ci-old", None)).await?.0, 200);
        let theirs = rig.member("sub-new")?;
        let (_, standing) = rig.get(&theirs, "/v1/me/standing").await?;
        assert_eq!(standing["state"], "left");
        Ok(())
    })
    .await
}

fn base64_url(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}
