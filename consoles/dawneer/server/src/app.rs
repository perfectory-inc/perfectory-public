//! Routes of the Dawneer server (root ADR-0116).
//!
//! `/auth/*` signs a staff member in and out, `/api/session` tells the screens who is signed in,
//! `/api/foundation/*` relays the allow-listed platform routes with the session's token, Zitadel's
//! sign-in pages are relayed on this origin (root ADR-0434 §2), and everything else is the built
//! screens.

use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::config::Config;
use crate::oidc::{self, Provider};
use crate::relay;
use crate::session::{Session, SessionStore, PENDING_TTL};

/// The session cookie. Its value is a random id; the tokens stay in [`SessionStore`], keyed by its hash.
pub const SESSION_COOKIE: &str = "dawneer_session";
/// The login cookie on https, binding a callback to the browser that began the sign-in.
///
/// The `__Secure-` prefix makes the browser refuse it from anything but a secure response;
/// `__Host-` would demand `Path=/`, and the cookie is meant for the callback alone.
pub const LOGIN_COOKIE_SECURE: &str = "__Secure-dawneer_login";
/// The login cookie on a local http run (a prefixed name needs `Secure`).
pub const LOGIN_COOKIE_PLAIN: &str = "dawneer_login";
/// The only path the login cookie is sent to.
const CALLBACK_PATH: &str = "/auth/callback";
/// The header every state-changing request echoes the session's CSRF value in.
pub const CSRF_HEADER: &str = "x-dawneer-csrf";
/// Refresh the access token when it has less than this left.
const REFRESH_MARGIN: Duration = Duration::from_mins(1);
/// How long an access token is taken to live when the issuer does not say.
const DEFAULT_ACCESS_LIFETIME: Duration = Duration::from_mins(5);
/// How long the session cookie is kept (the session store ends the session itself).
const SESSION_COOKIE_LIFETIME: cookie::time::Duration = cookie::time::Duration::hours(12);
/// Largest request body relayed (a decision is a few hundred bytes).
const BODY_LIMIT: usize = 64 * 1024;

/// Everything a request handler needs.
pub struct AppState {
    config: Config,
    provider: Provider,
    http: reqwest::Client,
    sessions: SessionStore,
}

impl AppState {
    /// Builds the state from settings and the discovered issuer.
    #[must_use]
    pub const fn new(
        config: Config,
        provider: Provider,
        http: reqwest::Client,
        sessions: SessionStore,
    ) -> Self {
        Self {
            config,
            provider,
            http,
            sessions,
        }
    }
}

/// Zitadel's browser paths, relayed to the issuer (root ADR-0434 §2): the authorize step, its
/// sign-in pages (password, second factor, enrolment) and sign-out. Its console and APIs are not
/// here, so they stay on the host's loopback.
const LOGIN_ROUTES: [&str; 6] = [
    "/oauth/v2/authorize",
    "/oauth/v2/authorize/{*rest}",
    "/ui/login",
    "/ui/login/",
    "/ui/login/{*rest}",
    "/oidc/v1/end_session",
];
/// Request headers a sign-in page needs from the browser; the rest (and the console's own session
/// cookie) stay here.
const LOGIN_REQUEST_HEADERS: [header::HeaderName; 5] = [
    header::ACCEPT,
    header::ACCEPT_LANGUAGE,
    header::CONTENT_TYPE,
    header::USER_AGENT,
    header::REFERER,
];
/// Hop-by-hop or recomputed response headers that are not passed back.
const LOGIN_DROPPED_RESPONSE_HEADERS: [header::HeaderName; 4] = [
    header::CONNECTION,
    header::TRANSFER_ENCODING,
    header::CONTENT_LENGTH,
    header::UPGRADE,
];

/// The server's router.
pub fn router(state: Arc<AppState>) -> Router {
    let web = ServeDir::new(&state.config.web_dir)
        .fallback(ServeFile::new(state.config.web_dir.join("index.html")));
    // Zitadel's pages carry their own security headers; the console's would break their scripts.
    let sign_in_pages = LOGIN_ROUTES
        .iter()
        .fold(Router::new(), |router, path| {
            router.route(path, any(login_relay))
        })
        .with_state(state.clone());
    Router::new()
        .route("/auth/login", get(login))
        .route(CALLBACK_PATH, get(callback))
        .route("/auth/logout", post(logout))
        .route("/api/session", get(session))
        .route("/api/foundation/{*path}", any(relay_route))
        .route("/api/data-catalog/{*path}", any(data_catalog_route))
        .fallback_service(web)
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
            ),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .with_state(state)
        .merge(sign_in_pages)
}

/// `host[:port]` of the console's origin, as Zitadel's public host header wants it.
fn public_host(base: &url::Url) -> String {
    let host = base.host_str().unwrap_or_default();
    base.port()
        .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"))
}

/// The `Cookie` header without the console's own session cookie: Zitadel never sees it.
fn cookies_for_issuer(headers: &HeaderMap) -> Option<String> {
    let kept: Vec<&str> = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .map(str::trim)
        .filter(|pair| {
            !pair.is_empty()
                && pair
                    .split_once('=')
                    .is_none_or(|(name, _)| name != SESSION_COOKIE)
        })
        .collect();
    (!kept.is_empty()).then(|| kept.join("; "))
}

/// A `Set-Cookie` value without its `Domain` attribute. Zitadel v2.65.1 scopes its user-agent cookie
/// to the instance's domain (`Domain=127.0.0.1`, measured 2026-11-07), which a browser on the
/// console's origin refuses, and sign-in then cannot hold its user agent; host-only, it is the
/// console origin's.
fn host_only(cookie: &str) -> String {
    cookie
        .split(';')
        .filter(|part| {
            !part
                .trim()
                .get(..7)
                .is_some_and(|name| name.eq_ignore_ascii_case("domain="))
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// Relays one of Zitadel's browser paths to the issuer on the host's loopback. Zitadel's documented
/// proxy contract: the instance is the request's host (the issuer's), the public origin is
/// `x-zitadel-public-host` (a trusted domain of the instance) and its scheme `x-forwarded-proto`,
/// so the pages and redirects name the console's origin. Tokens are not issued here: the code
/// exchange is the server's own call to the issuer, so `iss` stays the one Foundation expects.
async fn login_relay(
    State(state): State<Arc<AppState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if body.len() > BODY_LIMIT {
        return plain(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
    }
    let Ok(mut target) = state.config.issuer.join(uri.path()) else {
        return plain(StatusCode::BAD_REQUEST, "malformed path");
    };
    // The URL parser resolves `.` and `..` segments, `%2e` spellings included, so a path that
    // `{*rest}` matched could land on any issuer path (security audit run-1 NV-1). Only the path
    // that was matched is relayed.
    if target.path() != uri.path() {
        return plain(StatusCode::BAD_REQUEST, "malformed path");
    }
    target.set_query(uri.query());
    let mut request = state
        .http
        .request(method, target)
        .header(
            "x-zitadel-public-host",
            public_host(&state.config.public_base),
        )
        .header("x-forwarded-proto", state.config.public_base.scheme())
        .body(body.to_vec());
    for name in &LOGIN_REQUEST_HEADERS {
        for value in headers.get_all(name) {
            request = request.header(name, value.clone());
        }
    }
    if let Some(cookies) = cookies_for_issuer(&headers) {
        request = request.header(header::COOKIE, cookies);
    }
    let upstream = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(%error, "sign-in relay failed");
            return plain(
                StatusCode::BAD_GATEWAY,
                "the sign-in service is unavailable",
            );
        }
    };
    let status = upstream.status();
    let mut passed = upstream.headers().clone();
    for name in &LOGIN_DROPPED_RESPONSE_HEADERS {
        passed.remove(name);
    }
    let cookies: Vec<HeaderValue> = passed
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| HeaderValue::from_str(&host_only(v)).ok())
        .collect();
    passed.remove(header::SET_COOKIE);
    for cookie in cookies {
        passed.append(header::SET_COOKIE, cookie);
    }
    let bytes = upstream.bytes().await.unwrap_or_default();
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = status;
    *response.headers_mut() = passed;
    response
}

fn plain(status: StatusCode, message: &'static str) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], message).into_response()
}

/// The session cookie: a random id, `HttpOnly`, `SameSite=Lax`, `Secure` always, `Path=/`.
///
/// `Secure` holds on the local `http://127.0.0.1` default too: browsers treat loopback as a secure
/// context and keep a `Secure` cookie it sets, so no deployment can send the session in the clear.
fn session_cookie(value: String) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, value))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(true)
        .build()
}

/// The login cookie, holding a random value for one sign-in.
///
/// `HttpOnly`, `SameSite=Lax` (the issuer's redirect back is a top-level GET), `Secure` always,
/// `__Secure-` on https, `Path=/auth/callback`, gone when the pending sign-in is.
fn login_cookie(state: &AppState, value: String) -> Cookie<'static> {
    let name = if state.config.secure_cookies() {
        LOGIN_COOKIE_SECURE
    } else {
        LOGIN_COOKIE_PLAIN
    };
    Cookie::build((name, value))
        .path(CALLBACK_PATH)
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(true)
        .build()
}

async fn login(State(state): State<Arc<AppState>>) -> Response {
    let Ok(binding) = oidc::random_token(32) else {
        return plain(StatusCode::SERVICE_UNAVAILABLE, "no randomness available");
    };
    let authorization = state.provider.authorize();
    if let Err(error) = state
        .sessions
        .begin(
            &authorization.state,
            authorization.verifier,
            authorization.nonce,
            &binding,
        )
        .await
    {
        tracing::error!(%error, "sign-in could not be remembered");
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "sign-in is unavailable; try again",
        );
    }
    let mut cookie = login_cookie(&state, binding);
    cookie.set_max_age(cookie::time::Duration::try_from(PENDING_TTL).ok());
    let jar = CookieJar::new().add(cookie);
    (jar, Redirect::to(authorization.url.as_str())).into_response()
}

#[derive(Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// Ends a sign-in. Whatever the outcome, the login cookie is cleared: it binds one sign-in only.
async fn callback(
    State(state): State<Arc<AppState>>,
    jar: CookieJar,
    Query(query): Query<CallbackQuery>,
) -> Response {
    let clear = login_cookie(&state, String::new());
    let presented = jar.get(clear.name()).map(|c| c.value().to_owned());
    let jar = jar.remove(clear);
    (
        jar,
        finish_sign_in(&state, query, presented.as_deref()).await,
    )
        .into_response()
}

async fn finish_sign_in(
    state: &AppState,
    query: CallbackQuery,
    presented: Option<&str>,
) -> Response {
    if let Some(error) = query.error {
        tracing::warn!(%error, "issuer returned an error to the callback");
        return plain(StatusCode::BAD_REQUEST, "sign-in was not completed");
    }
    let (Some(code), Some(login_state)) = (query.code, query.state) else {
        return plain(StatusCode::BAD_REQUEST, "callback is missing code or state");
    };
    let Some(pending) = state.sessions.finish(&login_state).await else {
        return plain(
            StatusCode::BAD_REQUEST,
            "unknown or expired sign-in; start again",
        );
    };
    // The pending sign-in is spent either way, so a carried link cannot be tried twice.
    if !presented.is_some_and(|value| pending.started_in(value)) {
        tracing::warn!("callback without the login cookie of the browser that began the sign-in");
        return plain(
            StatusCode::BAD_REQUEST,
            "this sign-in was started in another browser; start again",
        );
    }
    let (identity, tokens) = match state
        .provider
        .finish(&state.http, code, pending.verifier, pending.nonce)
        .await
    {
        Ok(signed_in) => signed_in,
        Err(error) => {
            tracing::warn!(%error, "sign-in refused");
            return plain(
                StatusCode::BAD_GATEWAY,
                "the sign-in could not be completed",
            );
        }
    };
    let (Ok(id), Ok(csrf)) = (oidc::random_token(32), oidc::random_token(32)) else {
        return plain(StatusCode::SERVICE_UNAVAILABLE, "no randomness available");
    };
    tracing::info!(sub = %identity.sub, "staff signed in");
    let session = Session::new(identity, tokens, csrf, DEFAULT_ACCESS_LIFETIME);
    if let Err(error) = state.sessions.insert(&id, &session).await {
        tracing::error!(%error, "session could not be stored");
        return plain(
            StatusCode::SERVICE_UNAVAILABLE,
            "sign-in is unavailable; try again",
        );
    }
    let mut cookie = session_cookie(id);
    cookie.set_max_age(SESSION_COOKIE_LIFETIME);
    let jar = CookieJar::new().add(cookie);
    (jar, Redirect::to("/")).into_response()
}

/// A state-changing request must come from this origin and echo the session's CSRF value.
fn csrf_ok(state: &AppState, headers: &HeaderMap, session: &Session) -> bool {
    let origin_ok = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|origin| {
            origin.trim_end_matches('/') == state.config.public_base.as_str().trim_end_matches('/')
        });
    let echoed = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok());
    origin_ok && echoed == Some(session.csrf.as_str())
}

async fn current(state: &AppState, headers: &HeaderMap) -> Option<(String, Session)> {
    let id = CookieJar::from_headers(headers)
        .get(SESSION_COOKIE)?
        .value()
        .to_owned();
    let session = state.sessions.get(&id).await?;
    Some((id, session))
}

async fn logout(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some((id, session)) = current(&state, &headers).await else {
        return plain(StatusCode::UNAUTHORIZED, "not signed in");
    };
    if !csrf_ok(&state, &headers, &session) {
        return plain(StatusCode::FORBIDDEN, "missing or wrong CSRF token");
    }
    state.sessions.remove(&id).await;
    let end_session = state.provider.end_session_endpoint.clone().map(|mut url| {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("client_id", state.provider.client_id());
        pairs.append_pair(
            "post_logout_redirect_uri",
            state.config.public_base.as_str(),
        );
        if let Some(hint) = &session.id_token {
            pairs.append_pair("id_token_hint", hint);
        }
        drop(pairs);
        url.to_string()
    });
    // A removal cookie is sent only for a cookie the request brought (cookie 0.18 `CookieJar::remove`).
    let jar = CookieJar::from_headers(&headers).remove(session_cookie(String::new()));
    (
        jar,
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "end_session_url": end_session })),
    )
        .into_response()
}

async fn session(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some((_, session)) = current(&state, &headers).await else {
        return plain(StatusCode::UNAUTHORIZED, "not signed in");
    };
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({
            "sub": session.identity.sub,
            "name": session.identity.name,
            "email": session.identity.email,
            "csrf": session.csrf,
        })),
    )
        .into_response()
}

/// The session's access token, refreshed first if it is about to expire.
async fn access_token(state: &AppState, id: &str, session: &Session) -> Option<String> {
    if session.access_remaining() > REFRESH_MARGIN {
        return Some(session.access_token.clone());
    }
    let refresh_token = session.refresh_token.as_deref()?;
    match state.provider.refresh(&state.http, refresh_token).await {
        Ok(tokens) => {
            let token = tokens.access_token.clone();
            state
                .sessions
                .update_tokens(
                    id,
                    tokens.access_token,
                    tokens.refresh_token,
                    tokens.expires_in.unwrap_or(DEFAULT_ACCESS_LIFETIME),
                )
                .await;
            Some(token)
        }
        Err(error) => {
            tracing::warn!(%error, "refresh failed; the session ends");
            state.sessions.remove(id).await;
            None
        }
    }
}

async fn relay_route(
    State(state): State<Arc<AppState>>,
    Path(path): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let request = Relayed {
        path,
        method,
        uri,
        headers,
        body,
    };
    relay(&state, request, "catalog/v1", relay::allowed).await
}

/// The staff data catalog (root ADR-0119): the same relay, to Foundation's data catalog API.
async fn data_catalog_route(
    State(state): State<Arc<AppState>>,
    Path(path): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let request = Relayed {
        path,
        method,
        uri,
        headers,
        body,
    };
    relay(
        &state,
        request,
        "data-catalog/v1",
        relay::data_catalog_allowed,
    )
    .await
}

/// A browser request to relay.
struct Relayed {
    path: String,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
}

/// Relays an allow-listed request to `<foundation>/<base>/<path>` with the session's token.
async fn relay(
    state: &Arc<AppState>,
    request: Relayed,
    base: &str,
    allowed: fn(&Method, &str) -> bool,
) -> Response {
    let Relayed {
        path,
        method,
        uri,
        headers,
        body,
    } = request;
    let state = state.clone();
    let Some((id, session)) = current(&state, &headers).await else {
        return plain(StatusCode::UNAUTHORIZED, "not signed in");
    };
    if method != Method::GET && !csrf_ok(&state, &headers, &session) {
        return plain(StatusCode::FORBIDDEN, "missing or wrong CSRF token");
    }
    if !allowed(&method, &path) {
        return plain(StatusCode::NOT_FOUND, "not a console route");
    }
    if body.len() > BODY_LIMIT {
        return plain(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
    }
    let Some(token) = access_token(&state, &id, &session).await else {
        return plain(StatusCode::UNAUTHORIZED, "session expired; sign in again");
    };
    let Ok(mut target) = state.config.foundation_base.join(&format!("{base}/{path}")) else {
        return plain(StatusCode::BAD_REQUEST, "malformed path");
    };
    target.set_query(uri.query());
    let mut request = state
        .http
        .request(method, target)
        .bearer_auth(token)
        .body(body.to_vec());
    for name in [header::CONTENT_TYPE.as_str(), "idempotency-key"] {
        if let Some(value) = headers.get(name) {
            request = request.header(name, value.clone());
        }
    }
    let upstream = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(%error, "foundation relay failed");
            return plain(StatusCode::BAD_GATEWAY, "Foundation is unavailable");
        }
    };
    let status =
        StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let content_type = upstream
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .cloned();
    let bytes = upstream.bytes().await.unwrap_or_default();
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(value) = content_type.and_then(|v| HeaderValue::from_bytes(v.as_bytes()).ok()) {
        response.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    response
}
