//! The whole sign-in → Foundation relay → sign-out path against a fake issuer and a fake Foundation.

use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};

use axum::body::{to_bytes, Body};
use axum::extract::{Form, Path, State};
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use dawneer_server::app::{router, AppState, CSRF_HEADER, LOGIN_COOKIE_PLAIN, SESSION_COOKIE};
use dawneer_server::config::Config;
use dawneer_server::oidc::Provider;
use dawneer_server::session::SessionStore;
use openidconnect::core::{
    CoreIdToken, CoreIdTokenClaims, CoreJsonWebKeySet, CoreJwsSigningAlgorithm,
    CoreRsaPrivateSigningKey,
};
use openidconnect::{
    AccessToken, Audience, EmptyAdditionalClaims, IssuerUrl, JsonWebKeyId, Nonce,
    PrivateSigningKey as _, StandardClaims, SubjectIdentifier,
};
use rsa::pkcs1::{EncodeRsaPrivateKey as _, LineEnding};
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tower::ServiceExt;
use url::Url;

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

const CLIENT_ID: &str = "dawneer-test-client";
const CLIENT_SECRET: &str = "dawneer-test-secret";
const PROJECT: &str = "999990000000000001";
const ORG: &str = "999990000000000002";
const ITEM: &str = "00000000-0000-5000-8000-000000000001";
const SUBJECT: &str = "999990000000000042";

/// The PKCE S256 challenge of a verifier (RFC 7636 §4.2), as the issuer computes it.
fn pkce_challenge(verifier: &str) -> String {
    use base64::Engine as _;
    use sha2::Digest as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier))
}

/// An RSA key made once per test binary, as PKCS#1 PEM: no private key is committed.
fn rsa_pem(slot: &'static OnceLock<String>) -> &'static str {
    slot.get_or_init(|| {
        let key = rsa::RsaPrivateKey::new(&mut rand::rngs::OsRng, 2048)
            .unwrap_or_else(|error| unreachable!("an RSA key could not be made: {error}"));
        key.to_pkcs1_pem(LineEnding::LF)
            .unwrap_or_else(|error| unreachable!("the RSA key could not be encoded: {error}"))
            .to_string()
    })
}

fn issuer_key() -> Result<CoreRsaPrivateSigningKey, String> {
    static PEM: OnceLock<String> = OnceLock::new();
    CoreRsaPrivateSigningKey::from_pem(
        rsa_pem(&PEM),
        Some(JsonWebKeyId::new("issuer-key".to_owned())),
    )
}

/// A key the issuer never published, with the issuer's key id.
fn stranger_key() -> Result<CoreRsaPrivateSigningKey, String> {
    static PEM: OnceLock<String> = OnceLock::new();
    CoreRsaPrivateSigningKey::from_pem(
        rsa_pem(&PEM),
        Some(JsonWebKeyId::new("issuer-key".to_owned())),
    )
}

/// How the fake issuer's next ID token is made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum IdTokenKind {
    /// Signed with the published key, for this client and project, with the sign-in's nonce.
    #[default]
    Genuine,
    /// Carries another nonce: a token issued for some other sign-in.
    OtherNonce,
    /// Signed with a key the issuer never published.
    StrangerKey,
    /// Also names an audience the console does not trust.
    ForeignAudience,
    /// Already expired.
    Expired,
    /// The token response carries no ID token.
    Missing,
    /// The person gave their credentials an hour ago.
    Stale,
}

/// What the fake issuer expects the verifier to hash to, the nonce the sign-in sent, and how its
/// next ID token is made.
#[derive(Default)]
struct Issuer {
    base: Mutex<String>,
    challenge: Mutex<String>,
    nonce: Mutex<String>,
    kind: Mutex<IdTokenKind>,
    /// How many seconds a sign-in's access token lives.
    lifetime: Mutex<u64>,
    /// The refresh token that works now; each works once.
    refresh: Mutex<String>,
    /// The access token that stands now; a refresh replaces it.
    access: Mutex<String>,
    /// The project roles the account holds now.
    roles: Mutex<Vec<&'static str>>,
    /// Whether the account was turned off.
    off: Mutex<bool>,
    /// What a refresh answers instead, when set.
    refresh_error: Mutex<Option<(StatusCode, &'static str)>>,
}

const ROLES: &str = "urn:zitadel:iam:org:project:roles";

fn role_claim(roles: &[&str]) -> Value {
    roles
        .iter()
        .map(|role| ((*role).to_owned(), json!({ ORG: "staff.example.test" })))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

impl Issuer {
    /// Issues the access token `name`, a JWT naming the account's roles, in the last one's place.
    async fn access_token(&self, name: &str) -> String {
        use base64::Engine as _;
        let claims = json!({ ROLES: role_claim(&self.roles.lock().await) }).to_string();
        let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims);
        let token = format!("{name}.{claims}.signature");
        self.access.lock().await.clone_from(&token);
        token
    }

    async fn id_token(&self, access_token: &str) -> Result<Option<String>, String> {
        let kind = *self.kind.lock().await;
        if kind == IdTokenKind::Missing {
            return Ok(None);
        }
        let base = self.base.lock().await.clone();
        let mut audiences = vec![
            Audience::new(CLIENT_ID.to_owned()),
            Audience::new(PROJECT.to_owned()),
        ];
        if kind == IdTokenKind::ForeignAudience {
            audiences.push(Audience::new("another-application".to_owned()));
        }
        let now = chrono::Utc::now();
        let expiration = if kind == IdTokenKind::Expired {
            now - chrono::Duration::minutes(5)
        } else {
            now + chrono::Duration::hours(1)
        };
        let nonce = if kind == IdTokenKind::OtherNonce {
            "another-sign-in".to_owned()
        } else {
            self.nonce.lock().await.clone()
        };
        let claims = CoreIdTokenClaims::new(
            IssuerUrl::new(base).map_err(|error| error.to_string())?,
            audiences,
            expiration,
            now,
            StandardClaims::new(SubjectIdentifier::new(SUBJECT.to_owned())),
            EmptyAdditionalClaims {},
        )
        .set_nonce(Some(Nonce::new(nonce)))
        .set_auth_time(Some(if kind == IdTokenKind::Stale {
            now - chrono::Duration::hours(1)
        } else {
            now
        }));
        let key = if kind == IdTokenKind::StrangerKey {
            stranger_key()?
        } else {
            issuer_key()?
        };
        let token = CoreIdToken::new(
            claims,
            &key,
            CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
            Some(&AccessToken::new(access_token.to_owned())),
            None,
        )
        .map_err(|error| error.to_string())?;
        Ok(Some(token.to_string()))
    }
}

async fn discovery(State(issuer): State<Arc<Issuer>>) -> Json<Value> {
    let base = issuer.base.lock().await.clone();
    Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/v2/authorize"),
        "token_endpoint": format!("{base}/oauth/v2/token"),
        "userinfo_endpoint": format!("{base}/oidc/v1/userinfo"),
        "end_session_endpoint": format!("{base}/oidc/v1/end_session"),
        "introspection_endpoint": format!("{base}/oauth/v2/introspect"),
        "jwks_uri": format!("{base}/oauth/v2/keys"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
    }))
}

/// The issuer's published key; never the stranger's.
async fn keys() -> (StatusCode, Json<Value>) {
    match issuer_key() {
        Ok(key) => (
            StatusCode::OK,
            Json(json!(CoreJsonWebKeySet::new(vec![
                key.as_verification_key()
            ]))),
        ),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": error })),
        ),
    }
}

async fn token(
    State(issuer): State<Arc<Issuer>>,
    headers: HeaderMap,
    Form(form): Form<std::collections::HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    use base64::Engine as _;
    let expected = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{CLIENT_ID}:{CLIENT_SECRET}"))
    );
    if headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        != Some(expected.as_str())
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "invalid_client"})),
        );
    }
    if form.get("grant_type").map(String::as_str) == Some("refresh_token") {
        return refresh(&issuer, form.get("refresh_token")).await;
    }
    let verifier = form.get("code_verifier").cloned().unwrap_or_default();
    if form.get("code").map(String::as_str) != Some("code-ok")
        || pkce_challenge(&verifier) != *issuer.challenge.lock().await
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_grant"})),
        );
    }
    let access = issuer.access_token("access-1").await;
    let mut body = json!({
        "access_token": access,
        "token_type": "Bearer",
        "refresh_token": "refresh-1",
        "expires_in": *issuer.lifetime.lock().await,
    });
    "refresh-1".clone_into(&mut *issuer.refresh.lock().await);
    match issuer.id_token(&access).await {
        Ok(Some(id_token)) => body["id_token"] = json!(id_token),
        Ok(None) => {}
        Err(error) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": error })),
            );
        }
    }
    (StatusCode::OK, Json(body))
}

/// Swaps the refresh token for the next one, as Zitadel does; a used one is refused in its words.
async fn refresh(issuer: &Issuer, presented: Option<&String>) -> (StatusCode, Json<Value>) {
    if let Some((status, error)) = *issuer.refresh_error.lock().await {
        return (status, Json(json!({ "error": error })));
    }
    let mut live = issuer.refresh.lock().await;
    if *issuer.off.lock().await || presented != Some(&*live) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_request"})),
        );
    }
    "refresh-2".clone_into(&mut *live);
    drop(live);
    (
        StatusCode::OK,
        Json(json!({
            "access_token": issuer.access_token("access-2").await,
            "token_type": "Bearer",
            "refresh_token": "refresh-2",
            "expires_in": 3600,
        })),
    )
}

/// What a token stands for now, as Zitadel answers it: a replaced token and an account turned off are
/// no longer active, and the roles are the account's, not the token's.
async fn introspect(
    State(issuer): State<Arc<Issuer>>,
    Form(form): Form<std::collections::HashMap<String, String>>,
) -> Json<Value> {
    if *issuer.off.lock().await || form.get("token") != Some(&*issuer.access.lock().await) {
        return Json(json!({ "active": false }));
    }
    Json(json!({ "active": true, ROLES: role_claim(&issuer.roles.lock().await) }))
}

async fn userinfo(headers: HeaderMap) -> (StatusCode, Json<Value>) {
    if headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|bearer| bearer.starts_with("Bearer access-1"))
    {
        (
            StatusCode::OK,
            Json(
                json!({"sub": SUBJECT, "name": "Synthetic Steward", "email": "steward@example.test"}),
            ),
        )
    } else {
        (StatusCode::UNAUTHORIZED, Json(json!({})))
    }
}

/// Echoes what reached Foundation.
async fn foundation(method: Method, Path(path): Path<String>, headers: HeaderMap) -> Json<Value> {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned)
    };
    Json(json!({
        "method": method.as_str(),
        "path": path,
        "authorization": header("authorization"),
        "idempotency_key": header("idempotency-key"),
        "if_match": header("if-match"),
        "staff_address": header("x-staff-address"),
    }))
}

/// What the member API was told of staff sessions: the token, the address and the event.
type Noted = Arc<Mutex<Vec<(String, String, Value)>>>;

async fn note_session(State(noted): State<Noted>, headers: HeaderMap, Json(event): Json<Value>) {
    let header = |name: &str| {
        let value = headers.get(name).and_then(|v| v.to_str().ok());
        value.unwrap_or_default().to_owned()
    };
    noted.lock().await.push((
        header("authorization"),
        header("x-staff-address"),
        event["event"].clone(),
    ));
}

async fn serve(app: Router) -> Result<String, std::io::Error> {
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
    let base = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(base)
}

struct Harness {
    app: Router,
    store: tower_sessions_memory_store::MemoryStore,
    issuer: Arc<Issuer>,
    noted: Noted,
}

async fn harness() -> Result<Harness, Box<dyn std::error::Error + Send + Sync>> {
    let issuer = Arc::new(Issuer::default());
    let issuer_base = serve(
        Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/oauth/v2/token", post(token))
            .route("/oauth/v2/introspect", post(introspect))
            .route("/oauth/v2/keys", get(keys))
            .route("/oidc/v1/userinfo", get(userinfo))
            .with_state(issuer.clone()),
    )
    .await?;
    *issuer.base.lock().await = issuer_base.clone();
    *issuer.lifetime.lock().await = 3600;
    *issuer.roles.lock().await = vec!["Admin"];
    let foundation_base =
        serve(Router::new().route("/catalog/v1/{*path}", any(foundation))).await?;
    let noted = Noted::default();
    let listing_base = serve(
        Router::new()
            .route("/v1/staff/sessions", post(note_session))
            .with_state(noted.clone())
            .route("/v1/{*path}", any(foundation)),
    )
    .await?;
    let web_dir = std::env::temp_dir().join(format!("dawneer-web-{}", std::process::id()));
    std::fs::create_dir_all(&web_dir)?;
    std::fs::write(
        web_dir.join("index.html"),
        "<!doctype html><title>Dawneer</title>",
    )?;
    std::fs::create_dir_all(web_dir.join("assets"))?;
    std::fs::write(web_dir.join("assets/index-aBcD1234.js"), "export {};")?;
    let config = Config {
        bind: SocketAddr::from(([127, 0, 0, 1], 3120)),
        public_base: Url::parse("http://127.0.0.1:3120")?,
        issuer: Url::parse(&issuer_base)?,
        issuer_internal: None,
        project_id: PROJECT.to_owned(),
        org_id: ORG.to_owned(),
        client_id: CLIENT_ID.to_owned(),
        client_secret: CLIENT_SECRET.to_owned(),
        foundation_base: Url::parse(&foundation_base)?,
        listing_base: Url::parse(&listing_base)?,
        document_origin: Url::parse("https://documents.example.test")?,
        web_dir,
        database_url: None,
    };
    let http = reqwest::Client::new();
    let provider = Provider::discover(&http, &config).await?;
    let store = tower_sessions_memory_store::MemoryStore::default();
    Ok(Harness {
        app: router(Arc::new(AppState::new(
            config,
            provider,
            http,
            SessionStore::new(store.clone()),
        ))),
        store,
        issuer,
        noted,
    })
}

async fn body_json(
    response: axum::response::Response,
) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
    Ok(serde_json::from_slice(
        &to_bytes(response.into_body(), usize::MAX).await?,
    )?)
}

/// Every `Set-Cookie` of a response.
fn set_cookies(response: &axum::response::Response) -> Vec<String> {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(str::to_owned))
        .collect()
}

/// The `Set-Cookie` that names `name`, if any.
fn set_cookie_named(response: &axum::response::Response, name: &str) -> Option<String> {
    set_cookies(response)
        .into_iter()
        .find(|c| c.starts_with(&format!("{name}=")))
}

/// Leaves for the issuer: returns the sign-in's `state` and the `name=value` of the login cookie
/// the browser was given.
async fn begin_sign_in(
    h: &Harness,
) -> Result<(String, String), Box<dyn std::error::Error + Send + Sync>> {
    begin_sign_in_at(h, "/auth/login").await
}

/// [`begin_sign_in`] at `path`.
async fn begin_sign_in_at(
    h: &Harness,
    path: &str,
) -> Result<(String, String), Box<dyn std::error::Error + Send + Sync>> {
    let login = h
        .app
        .clone()
        .oneshot(Request::get(path).body(Body::empty())?)
        .await?;
    assert_eq!(login.status(), StatusCode::SEE_OTHER);
    let login_cookie = set_cookie_named(&login, LOGIN_COOKIE_PLAIN).ok_or("no login cookie")?;
    for attribute in [
        "HttpOnly",
        "Secure",
        "SameSite=Lax",
        "Path=/auth/callback",
        "Max-Age=600",
    ] {
        assert!(
            login_cookie.contains(attribute),
            "{attribute}: {login_cookie}"
        );
    }
    let login_pair = login_cookie
        .split(';')
        .next()
        .ok_or("empty login cookie")?
        .to_owned();
    let location = Url::parse(
        login
            .headers()
            .get(header::LOCATION)
            .ok_or("no redirect")?
            .to_str()?,
    )?;
    assert_eq!(
        location.as_str().split('?').next(),
        Some(format!("{}/oauth/v2/authorize", h.issuer.base.lock().await).as_str()),
        "the browser signs in at the issuer's own authorization endpoint, from its discovery document"
    );
    let query: std::collections::HashMap<_, _> = location.query_pairs().into_owned().collect();
    assert_eq!(
        query.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    assert!(
        query.get("scope").is_some_and(|s| s
            .contains(&format!("urn:zitadel:iam:org:project:id:{PROJECT}:aud"))
            && s.contains(&format!("urn:zitadel:iam:org:id:{ORG}"))),
        "the project audience scope is what makes Foundation accept the token"
    );
    assert_eq!(
        query.get("prompt").map(String::as_str),
        path.contains("ask=").then_some("login")
    );
    *h.issuer.challenge.lock().await = query.get("code_challenge").cloned().unwrap_or_default();
    let nonce = query.get("nonce").ok_or("the sign-in sends no nonce")?;
    assert!(
        nonce.len() >= 22,
        "the nonce is a fresh random value: {nonce}"
    );
    *h.issuer.nonce.lock().await = nonce.clone();
    let state = query.get("state").ok_or("no state")?.clone();
    Ok((state, login_pair))
}

/// Comes back from the issuer with its code, carrying `cookie` (if any).
async fn callback_with(
    h: &Harness,
    state: &str,
    cookie: Option<&str>,
) -> Result<axum::response::Response, Box<dyn std::error::Error + Send + Sync>> {
    let mut request = Request::get(format!("/auth/callback?code=code-ok&state={state}"));
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    Ok(h.app.clone().oneshot(request.body(Body::empty())?).await?)
}

/// Leaves for the issuer and comes back with its code in the same browser; returns the callback's
/// response.
async fn sign_in_callback(
    h: &Harness,
) -> Result<axum::response::Response, Box<dyn std::error::Error + Send + Sync>> {
    let (state, login_cookie) = begin_sign_in(h).await?;
    callback_with(h, &state, Some(&login_cookie)).await
}

/// Signs in and returns the session cookie and CSRF value.
async fn sign_in(
    h: &Harness,
) -> Result<(String, String), Box<dyn std::error::Error + Send + Sync>> {
    let callback = sign_in_callback(h).await?;
    assert_eq!(callback.status(), StatusCode::SEE_OTHER);
    assert!(
        set_cookie_named(&callback, LOGIN_COOKIE_PLAIN)
            .is_some_and(|c| c.contains("Max-Age=0") && c.contains("Path=/auth/callback")),
        "the login cookie is spent: {:?}",
        set_cookies(&callback)
    );
    let cookie = set_cookie_named(&callback, SESSION_COOKIE).ok_or("no cookie")?;
    assert!(
        cookie.contains("HttpOnly") && cookie.contains("Secure") && cookie.contains("SameSite=Lax"),
        "{cookie}"
    );
    let pair = cookie.split(';').next().ok_or("empty cookie")?.to_owned();
    let session = h
        .app
        .clone()
        .oneshot(
            Request::get("/api/session")
                .header(header::COOKIE, &pair)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(session.status(), StatusCode::OK);
    let body = body_json(session).await?;
    assert_eq!(body["name"], "Synthetic Steward");
    assert!(
        body.get("access_token").is_none(),
        "the browser never sees a token"
    );
    let csrf = body["csrf"].as_str().ok_or("no csrf")?.to_owned();
    Ok((pair, csrf))
}

#[tokio::test]
async fn nothing_is_open_before_signing_in() -> TestResult {
    let h = harness().await?;
    for uri in ["/api/session", "/api/foundation/lineage-review/items"] {
        let response = h
            .app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty())?)
            .await?;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }
    Ok(())
}

/// Security audit run-1 §5.1 (login CSRF): a code and state carried to another browser — one
/// without the login cookie the sign-in set, or with another sign-in's — sign nobody in, and the
/// sign-in cannot be finished afterwards by its own browser either.
#[tokio::test]
async fn a_callback_from_another_browser_signs_nobody_in() -> TestResult {
    let h = harness().await?;
    let (_, other_browser) = begin_sign_in(&h).await?;
    let (state, own_browser) = begin_sign_in(&h).await?;
    for carried in [
        None,
        Some(other_browser.as_str()),
        Some("dawneer_login=forged"),
    ] {
        let (state, _) = begin_sign_in(&h).await?;
        let callback = callback_with(&h, &state, carried).await?;
        assert_eq!(callback.status(), StatusCode::BAD_REQUEST, "{carried:?}");
        assert!(
            set_cookie_named(&callback, SESSION_COOKIE).is_none(),
            "{carried:?}: no session cookie"
        );
    }
    let foreign = callback_with(&h, &state, Some(&other_browser)).await?;
    assert_eq!(foreign.status(), StatusCode::BAD_REQUEST);
    let own = callback_with(&h, &state, Some(&own_browser)).await?;
    assert_eq!(
        own.status(),
        StatusCode::BAD_REQUEST,
        "a refused callback spends the sign-in"
    );
    Ok(())
}

#[tokio::test]
async fn a_callback_with_an_unknown_state_is_refused() -> TestResult {
    let h = harness().await?;
    let forged = h
        .app
        .clone()
        .oneshot(Request::get("/auth/callback?code=code-ok&state=forged").body(Body::empty())?)
        .await?;
    assert_eq!(forged.status(), StatusCode::BAD_REQUEST);
    Ok(())
}

#[tokio::test]
async fn a_signed_in_steward_reaches_only_the_listed_routes_with_their_token() -> TestResult {
    let h = harness().await?;
    let (cookie, csrf) = sign_in(&h).await?;

    let list = h
        .app
        .clone()
        .oneshot(
            Request::get("/api/foundation/lineage-review/items?limit=5")
                .header(header::COOKIE, &cookie)
                .header("cf-connecting-ip", "192.0.2.7")
                .header("x-staff-address", "198.51.100.9")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(list.status(), StatusCode::OK);
    let echoed = body_json(list).await?;
    assert!(
        carries(&echoed["authorization"], "access-1"),
        "the server attaches the session's token"
    );
    assert_eq!(
        echoed["staff_address"], "192.0.2.7",
        "the address is Cloudflare's word, not the browser's"
    );

    let other = h
        .app
        .clone()
        .oneshot(
            // Complexes are listed; their attachments are not.
            Request::get(
                "/api/foundation/complexes/00000000-0000-5000-8000-000000000001/attachments",
            )
            .header(header::COOKIE, &cookie)
            .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        other.status(),
        StatusCode::NOT_FOUND,
        "an unlisted route is not relayed"
    );

    let decide = |csrf: Option<&str>| -> Result<Request<Body>, axum::http::Error> {
        let mut request = Request::post(format!(
            "/api/foundation/lineage-review/items/{ITEM}/decisions"
        ))
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", "decide-key-0001");
        if let Some(csrf) = csrf {
            request = request.header(CSRF_HEADER, csrf);
        }
        request.body(Body::from("{}"))
    };
    let forged = h.app.clone().oneshot(decide(None)?).await?;
    assert_eq!(
        forged.status(),
        StatusCode::FORBIDDEN,
        "a write without the CSRF value is refused"
    );
    let wrong = h.app.clone().oneshot(decide(Some("wrong"))?).await?;
    assert_eq!(wrong.status(), StatusCode::FORBIDDEN);
    let decided = h.app.clone().oneshot(decide(Some(&csrf))?).await?;
    assert_eq!(decided.status(), StatusCode::OK);
    let echoed = body_json(decided).await?;
    assert_eq!(
        echoed["idempotency_key"], "decide-key-0001",
        "business headers pass through"
    );
    assert_eq!(echoed["method"], "POST");
    Ok(())
}

/// Whether the `authorization` that reached a service is the access token `name`.
fn carries(authorization: &Value, name: &str) -> bool {
    authorization
        .as_str()
        .and_then(|sent| sent.strip_prefix("Bearer "))
        .is_some_and(|token| token.split('.').next() == Some(name))
}

/// Relays one read with the session's cookie; the status and the token that reached Foundation.
async fn read_with(
    h: &Harness,
    cookie: &str,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error + Send + Sync>> {
    let response = h
        .app
        .clone()
        .oneshot(
            Request::get("/api/foundation/lineage-review/items?limit=5")
                .header(header::COOKIE, cookie)
                .body(Body::empty())?,
        )
        .await?;
    let status = response.status();
    if status != StatusCode::OK {
        return Ok((status, Value::Null));
    }
    Ok((status, body_json(response).await?["authorization"].take()))
}

/// A screen left alone asks for several things at once when it wakes.
#[tokio::test]
async fn requests_at_once_refresh_an_ended_token_once() -> TestResult {
    let h = harness().await?;
    *h.issuer.lifetime.lock().await = 0;
    let (cookie, _) = sign_in(&h).await?;

    let (a, b, c) = tokio::join!(
        read_with(&h, &cookie),
        read_with(&h, &cookie),
        read_with(&h, &cookie)
    );
    for answer in [a?, b?, c?] {
        assert_eq!(answer.0, StatusCode::OK);
        assert!(carries(&answer.1, "access-2"));
    }
    Ok(())
}

#[tokio::test]
async fn an_issuer_that_cannot_answer_ends_no_session() -> TestResult {
    let h = harness().await?;
    *h.issuer.lifetime.lock().await = 0;
    let (cookie, _) = sign_in(&h).await?;
    *h.issuer.refresh_error.lock().await =
        Some((StatusCode::INTERNAL_SERVER_ERROR, "server_error"));

    assert_eq!(
        read_with(&h, &cookie).await?.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    *h.issuer.refresh_error.lock().await = None;
    assert_eq!(read_with(&h, &cookie).await?.0, StatusCode::OK);
    Ok(())
}

/// The account is turned off while its token has an hour left.
#[tokio::test]
async fn an_account_turned_off_is_out_at_its_next_request() -> TestResult {
    let h = harness().await?;
    let (cookie, _) = sign_in(&h).await?;
    assert_eq!(read_with(&h, &cookie).await?.0, StatusCode::OK);
    *h.issuer.off.lock().await = true;
    assert_eq!(read_with(&h, &cookie).await?.0, StatusCode::UNAUTHORIZED);
    // Gone, not only refused once.
    *h.issuer.off.lock().await = false;
    assert_eq!(read_with(&h, &cookie).await?.0, StatusCode::UNAUTHORIZED);
    Ok(())
}

/// The services go by the roles a token names, so the next request carries one without it.
#[tokio::test]
async fn a_role_taken_away_is_gone_from_the_next_request() -> TestResult {
    let h = harness().await?;
    *h.issuer.roles.lock().await = vec!["Admin", "Operator"];
    let (cookie, _) = sign_in(&h).await?;
    let relayed_roles = |token: Value| {
        dawneer_server::oidc::issued_roles(token.as_str().unwrap_or_default())
            .into_iter()
            .collect::<Vec<_>>()
    };
    let before = read_with(&h, &cookie).await?.1;
    assert_eq!(relayed_roles(before), ["Admin", "Operator"]);
    *h.issuer.roles.lock().await = vec!["Operator"];
    let after = read_with(&h, &cookie).await?.1;
    assert_eq!(relayed_roles(after), ["Operator"]);
    // With none left nothing is relayed, and the person stays signed in.
    h.issuer.roles.lock().await.clear();
    assert_eq!(read_with(&h, &cookie).await?.0, StatusCode::FORBIDDEN);
    Ok(())
}

/// Zitadel refuses the refresh token of an account that may not sign in.
#[tokio::test]
async fn a_refused_refresh_ends_the_session() -> TestResult {
    let h = harness().await?;
    *h.issuer.lifetime.lock().await = 0;
    let (cookie, _) = sign_in(&h).await?;
    *h.issuer.refresh_error.lock().await = Some((StatusCode::BAD_REQUEST, "invalid_request"));

    assert_eq!(read_with(&h, &cookie).await?.0, StatusCode::UNAUTHORIZED);
    // Gone, not only refused once.
    *h.issuer.refresh_error.lock().await = None;
    assert_eq!(read_with(&h, &cookie).await?.0, StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test]
async fn a_reviewer_publishes_a_listing_at_the_version_they_read() -> TestResult {
    let h = harness().await?;
    let (cookie, csrf) = sign_in(&h).await?;

    let published = h
        .app
        .clone()
        .oneshot(
            Request::post(format!("/api/listing/listings/{ITEM}:publish"))
                .header(header::COOKIE, &cookie)
                .header(CSRF_HEADER, &csrf)
                .header("if-match", "\"3\"")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(published.status(), StatusCode::OK);
    let echoed = body_json(published).await?;
    assert_eq!(echoed["path"], format!("listings/{ITEM}:publish"));
    assert_eq!(
        echoed["if_match"], "\"3\"",
        "the version reaches the listing API"
    );
    assert!(carries(&echoed["authorization"], "access-1"));

    let submit = h
        .app
        .clone()
        .oneshot(
            Request::post(format!("/api/listing/listings/{ITEM}:submit"))
                .header(header::COOKIE, &cookie)
                .header(CSRF_HEADER, &csrf)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        submit.status(),
        StatusCode::NOT_FOUND,
        "submitting is the owner's"
    );
    Ok(())
}

#[tokio::test]
async fn signing_out_ends_the_session() -> TestResult {
    let h = harness().await?;
    let (cookie, csrf) = sign_in(&h).await?;
    let out = h
        .app
        .clone()
        .oneshot(
            Request::post("/auth/logout")
                .header(header::COOKIE, &cookie)
                .header(CSRF_HEADER, &csrf)
                .header("cf-connecting-ip", "192.0.2.7")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(out.status(), StatusCode::OK);
    assert!(out
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with(&format!("{SESSION_COOKIE}=;")) && v.contains("Max-Age=0")));
    let end = body_json(out).await?;
    let issuer_end = format!("{}/oidc/v1/end_session", h.issuer.base.lock().await);
    assert!(end["end_session_url"]
        .as_str()
        .is_some_and(|u| u.starts_with(&issuer_end)));
    let after = h
        .app
        .clone()
        .oneshot(
            Request::get("/api/session")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(after.status(), StatusCode::UNAUTHORIZED);

    // Both are on the member API's record, soon after.
    for _ in 0..100 {
        if h.noted.lock().await.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let noted = std::mem::take(&mut *h.noted.lock().await);
    assert!(noted
        .iter()
        .all(|(bearer, _, _)| carries(&json!(bearer), "access-1")));
    let noted: Vec<_> = noted
        .iter()
        .map(|(_, address, event)| (address.as_str(), event))
        .collect();
    assert_eq!(
        noted,
        [("", &json!("sign_in")), ("192.0.2.7", &json!("sign_out")),]
    );
    Ok(())
}

/// The issuer's own session outlives the console's: one left unused must not be answered by it.
#[tokio::test]
async fn whoever_gave_their_credentials_long_ago_is_asked_again() -> TestResult {
    let h = harness().await?;
    *h.issuer.kind.lock().await = IdTokenKind::Stale;
    let callback = sign_in_callback(&h).await?;
    assert_eq!(callback.status(), StatusCode::SEE_OTHER);
    let again = callback.headers()[header::LOCATION].to_str()?.to_owned();
    assert!(
        set_cookie_named(&callback, SESSION_COOKIE).is_none(),
        "nobody is signed in yet"
    );
    // An issuer that answers without asking even then signs nobody in, and is not asked for ever.
    let (state, cookie) = begin_sign_in_at(&h, &again).await?;
    let refused = callback_with(&h, &state, Some(&cookie)).await?;
    assert_eq!(refused.status(), StatusCode::BAD_GATEWAY);
    *h.issuer.kind.lock().await = IdTokenKind::Genuine;
    let (state, cookie) = begin_sign_in_at(&h, &again).await?;
    let done = callback_with(&h, &state, Some(&cookie)).await?;
    assert!(set_cookie_named(&done, SESSION_COOKIE).is_some());
    Ok(())
}

#[tokio::test]
async fn the_screens_tell_when_the_session_ends_and_say_when_the_person_acts() -> TestResult {
    let h = harness().await?;
    let (cookie, csrf) = sign_in(&h).await?;
    let act = |csrf: String| {
        let request = Request::post("/auth/active")
            .header(header::COOKIE, &cookie)
            .header(CSRF_HEADER, csrf)
            .body(Body::empty());
        let app = h.app.clone();
        async move { Ok::<_, Box<dyn std::error::Error + Send + Sync>>(app.oneshot(request?).await?) }
    };
    assert_eq!(act(csrf).await?.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        act("forged".to_owned()).await?.status(),
        StatusCode::FORBIDDEN
    );
    let session = h
        .app
        .clone()
        .oneshot(
            Request::get("/api/session")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())?,
        )
        .await?;
    let left = body_json(session).await?["ends_in_seconds"].as_u64();
    assert!(
        left.is_some_and(|left| (1790..=1800).contains(&left)),
        "{left:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_session_left_unused_goes_on_record_once() -> TestResult {
    use sha2::Digest as _;
    use tower_sessions_core::{session::Id, SessionStore as _};

    let h = harness().await?;
    // Unused for that long, its access token ran out as well.
    *h.issuer.lifetime.lock().await = 1;
    let (cookie, _) = sign_in(&h).await?;
    // Its last use is over: the record of it is gone, as the store drops an expired one.
    let id = cookie.split_once('=').ok_or("a cookie without a value")?.1;
    let used = sha2::Sha256::digest(format!("used:{id}"));
    let used = Id(i128::from_le_bytes(used[..16].try_into()?));
    assert!(h.store.load(&used).await?.is_some());
    h.store.delete(&used).await?;
    for _ in 0..2 {
        let asked = Request::get("/api/session")
            .header(header::COOKIE, &cookie)
            .header("cf-connecting-ip", "192.0.2.7")
            .body(Body::empty())?;
        let answer = h.app.clone().oneshot(asked).await?;
        assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    }
    for _ in 0..100 {
        if h.noted.lock().await.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let noted = std::mem::take(&mut *h.noted.lock().await);
    assert_eq!(noted.len(), 2);
    assert!(carries(&json!(noted[1].0), "access-2"));
    assert_eq!(
        (noted[1].1.as_str(), &noted[1].2),
        ("192.0.2.7", &json!("sign_out_idle"))
    );
    Ok(())
}

#[tokio::test]
async fn every_response_carries_the_security_headers() -> TestResult {
    let h = harness().await?;
    let page = h
        .app
        .clone()
        .oneshot(Request::get("/").body(Body::empty())?)
        .await?;
    let headers = page.headers();
    assert!(headers
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("frame-ancestors 'none'")
            && v.contains("img-src 'self' https://documents.example.test;")));
    assert_eq!(
        headers
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    Ok(())
}

#[tokio::test]
async fn a_browser_keeps_the_named_files_and_asks_again_for_the_page() -> TestResult {
    let h = harness().await?;
    for (path, status, kept) in [
        ("/", StatusCode::OK, "no-cache"),
        ("/listings/review", StatusCode::OK, "no-cache"),
        (
            "/assets/index-aBcD1234.js",
            StatusCode::OK,
            "public, max-age=31536000, immutable",
        ),
        (
            "/assets/index-gone0000.js",
            StatusCode::NOT_FOUND,
            "no-store",
        ),
        ("/api/session", StatusCode::UNAUTHORIZED, "no-store"),
    ] {
        let answer = h
            .app
            .clone()
            .oneshot(Request::get(path).body(Body::empty())?)
            .await?;
        assert_eq!(answer.status(), status, "{path}");
        assert_eq!(
            answer
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some(kept),
            "{path}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_id_token_that_does_not_verify_signs_nobody_in() -> TestResult {
    for kind in [
        IdTokenKind::OtherNonce,
        IdTokenKind::StrangerKey,
        IdTokenKind::ForeignAudience,
        IdTokenKind::Expired,
        IdTokenKind::Missing,
    ] {
        let h = harness().await?;
        *h.issuer.kind.lock().await = kind;
        let callback = sign_in_callback(&h).await?;
        assert_eq!(callback.status(), StatusCode::BAD_GATEWAY, "{kind:?}");
        assert!(
            set_cookie_named(&callback, SESSION_COOKIE).is_none(),
            "{kind:?}: no session cookie"
        );
    }
    Ok(())
}
