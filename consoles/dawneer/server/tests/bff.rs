//! The whole sign-in → relay → sign-out path against a fake issuer and a fake Foundation.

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
}

/// What the fake issuer expects the verifier to hash to, the nonce the sign-in sent, and how its
/// next ID token is made.
#[derive(Default)]
struct Issuer {
    base: Mutex<String>,
    challenge: Mutex<String>,
    nonce: Mutex<String>,
    kind: Mutex<IdTokenKind>,
}

impl Issuer {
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
        .set_nonce(Some(Nonce::new(nonce)));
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
    let verifier = form.get("code_verifier").cloned().unwrap_or_default();
    if form.get("code").map(String::as_str) != Some("code-ok")
        || pkce_challenge(&verifier) != *issuer.challenge.lock().await
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_grant"})),
        );
    }
    let mut body = json!({
        "access_token": "access-1",
        "token_type": "Bearer",
        "refresh_token": "refresh-1",
        "expires_in": 3600,
    });
    match issuer.id_token("access-1").await {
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

async fn userinfo(headers: HeaderMap) -> (StatusCode, Json<Value>) {
    if headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        == Some("Bearer access-1")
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

/// A sign-in page: echoes what reached the issuer and answers with its own headers.
async fn login_page(uri: axum::http::Uri, headers: HeaderMap) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned)
    };
    (
        [
            (
                header::CONTENT_SECURITY_POLICY,
                "script-src 'nonce-zitadel'",
            ),
            (
                header::SET_COOKIE,
                "zitadel.useragent=ua-2; Path=/; Domain=127.0.0.1; HttpOnly",
            ),
        ],
        Json(json!({
            "path": uri.path(),
            "query": uri.query(),
            "public_host": header("x-zitadel-public-host"),
            "proto": header("x-forwarded-proto"),
            "cookie": header("cookie"),
            "authorization": header("authorization"),
        })),
    )
        .into_response()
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
    }))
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
    issuer: Arc<Issuer>,
}

async fn harness() -> Result<Harness, Box<dyn std::error::Error + Send + Sync>> {
    let issuer = Arc::new(Issuer::default());
    let issuer_base = serve(
        Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/oauth/v2/token", post(token))
            .route("/oauth/v2/keys", get(keys))
            .route("/oidc/v1/userinfo", get(userinfo))
            .route("/ui/login/{*rest}", any(login_page))
            .with_state(issuer.clone()),
    )
    .await?;
    *issuer.base.lock().await = issuer_base.clone();
    let foundation_base =
        serve(Router::new().route("/catalog/v1/{*path}", any(foundation))).await?;
    let web_dir = std::env::temp_dir().join(format!("dawneer-web-{}", std::process::id()));
    std::fs::create_dir_all(&web_dir)?;
    std::fs::write(
        web_dir.join("index.html"),
        "<!doctype html><title>Dawneer</title>",
    )?;
    let config = Config {
        bind: SocketAddr::from(([127, 0, 0, 1], 3120)),
        public_base: Url::parse("http://127.0.0.1:3120")?,
        issuer: Url::parse(&issuer_base)?,
        project_id: PROJECT.to_owned(),
        client_id: CLIENT_ID.to_owned(),
        client_secret: CLIENT_SECRET.to_owned(),
        foundation_base: Url::parse(&foundation_base)?,
        web_dir,
        database_url: None,
    };
    let http = reqwest::Client::new();
    let provider = Provider::discover(&http, &config).await?;
    Ok(Harness {
        app: router(Arc::new(AppState::new(
            config,
            provider,
            http,
            SessionStore::default(),
        ))),
        issuer,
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
    let login = h
        .app
        .clone()
        .oneshot(Request::get("/auth/login").body(Body::empty())?)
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
        location.origin().ascii_serialization(),
        "http://127.0.0.1:3120",
        "the browser signs in on the console's origin, never the issuer's (root ADR-0434)"
    );
    assert_eq!(location.path(), "/oauth/v2/authorize");
    let query: std::collections::HashMap<_, _> = location.query_pairs().into_owned().collect();
    assert_eq!(
        query.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    assert!(
        query
            .get("scope")
            .is_some_and(|s| s.contains(&format!("urn:zitadel:iam:org:project:id:{PROJECT}:aud"))),
        "the project audience scope is what makes Foundation accept the token"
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
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(list.status(), StatusCode::OK);
    let echoed = body_json(list).await?;
    assert_eq!(
        echoed["authorization"], "Bearer access-1",
        "the server attaches the session's token"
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
    assert!(end["end_session_url"]
        .as_str()
        .is_some_and(|u| u.starts_with("http://127.0.0.1:3120/oidc/v1/end_session")));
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
        .is_some_and(|v| v.contains("frame-ancestors 'none'")));
    assert_eq!(
        headers
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    Ok(())
}

/// Security audit run-1 NV-1: a dot segment in a sign-in path would be resolved by the URL parser
/// to another issuer path (for example its metrics); such a path is refused, not relayed.
#[tokio::test]
async fn a_sign_in_path_that_climbs_out_of_its_route_is_refused() -> TestResult {
    let h = harness().await?;
    for path in [
        "/ui/login/../../debug/metrics",
        "/ui/login/%2e%2e/%2e%2e/debug/metrics",
        "/ui/login/.%2e/.%2E/oauth/v2/token",
        "/oauth/v2/authorize/../../../debug/healthz",
        "/ui/login/./login",
    ] {
        let response = h
            .app
            .clone()
            .oneshot(Request::get(path).body(Body::empty())?)
            .await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
    }
    Ok(())
}

#[tokio::test]
async fn sign_in_pages_are_relayed_on_the_console_origin_without_the_console_session() -> TestResult
{
    let h = harness().await?;
    let page = h
        .app
        .clone()
        .oneshot(
            Request::get("/ui/login/login?authRequestID=999990001")
                .header(
                    header::COOKIE,
                    format!("{SESSION_COOKIE}=console-secret; zitadel.useragent=ua-1"),
                )
                .header(header::AUTHORIZATION, "Bearer not-for-the-issuer")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(
        page.headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some("script-src 'nonce-zitadel'"),
        "Zitadel's pages keep their own security headers"
    );
    assert!(
        page.headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v == "zitadel.useragent=ua-2; Path=/; HttpOnly"),
        "the issuer's cookie becomes host-only on the console origin"
    );
    let seen = body_json(page).await?;
    assert_eq!(seen["path"], "/ui/login/login");
    assert_eq!(seen["query"], "authRequestID=999990001");
    assert_eq!(seen["public_host"], "127.0.0.1:3120");
    assert_eq!(seen["proto"], "http");
    assert_eq!(
        seen["cookie"], "zitadel.useragent=ua-1",
        "the console's session cookie never reaches the issuer"
    );
    assert_eq!(seen["authorization"], Value::Null);
    let console = h
        .app
        .clone()
        .oneshot(Request::get("/ui/console").body(Body::empty())?)
        .await?;
    let body = to_bytes(console.into_body(), usize::MAX).await?;
    assert!(
        body.starts_with(b"<!doctype html><title>Dawneer"),
        "Zitadel's own console is not relayed; the path falls to the screens"
    );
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
