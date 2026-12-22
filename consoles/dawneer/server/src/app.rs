//! Routes of the Dawneer server.
//!
//! `/auth/*` signs a staff member in and out, `/api/session` tells the screens who is signed in,
//! `/api/foundation/*` relays the allow-listed platform routes with the session's token, and
//! everything else is the built screens. The browser signs in at the issuer's own pages (root
//! The issuer is public on AWS).

use std::net::IpAddr;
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
use url::Url;

use crate::config::Config;
use crate::oidc::{self, OidcError, Provider};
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
/// The browser's address: Cloudflare writes this header over whatever was sent, and its tunnel is the one way in.
const BROWSER_ADDRESS: &str = "cf-connecting-ip";
/// The header the services take that address in, for a staff member's audit events (foundation-shared-kernel
/// `staff_address.rs`).
const STAFF_ADDRESS: &str = "x-staff-address";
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
    /// Held while a session refreshes or ends. shortcut: one for everybody, so a slow issuer makes staff
    /// wait in line; one per session when they are more than a few dozen.
    refreshing: tokio::sync::Mutex<()>,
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
            refreshing: tokio::sync::Mutex::const_new(()),
        }
    }
}

/// The screens' content policy: this server alone, and the pictures of members' documents from where they are kept.
fn content_policy(document_origin: &url::Url) -> HeaderValue {
    let policy = format!(
        "default-src 'self'; img-src 'self' {}; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        document_origin.origin().ascii_serialization()
    );
    HeaderValue::try_from(policy).unwrap_or_else(|_| HeaderValue::from_static("default-src 'none'"))
}

/// The server's router.
pub fn router(state: Arc<AppState>) -> Router {
    let web = ServeDir::new(&state.config.web_dir)
        .fallback(ServeFile::new(state.config.web_dir.join("index.html")));
    // Vite names every file under assets/ after its content, so a browser keeps one for good; the page that names them
    // is asked for again every time.
    let web = Router::new()
        .fallback_service(web)
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache"),
        ));
    let assets = Router::new()
        .fallback_service(ServeDir::new(state.config.web_dir.join("assets")))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            |response: &Response| {
                HeaderValue::try_from(if response.status() == StatusCode::NOT_FOUND {
                    "no-store"
                } else {
                    "public, max-age=31536000, immutable"
                })
                .ok()
            },
        ));
    Router::new()
        .route("/auth/login", get(login))
        .route(CALLBACK_PATH, get(callback))
        .route("/auth/logout", post(logout))
        .route("/auth/active", post(active))
        .route("/api/session", get(session))
        .route("/api/foundation/{*path}", any(relay_route))
        .route("/api/data-catalog/{*path}", any(data_catalog_route))
        .route("/api/listing/{*path}", any(listing_route))
        .route("/api/member/{*path}", any(member_route))
        .nest("/assets", assets)
        .fallback_service(web)
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            content_policy(&state.config.document_origin),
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

#[derive(Deserialize)]
struct LoginQuery {
    /// Present when the person is asked for their credentials whatever session the issuer holds.
    ask: Option<String>,
}

async fn login(State(state): State<Arc<AppState>>, Query(query): Query<LoginQuery>) -> Response {
    let Ok(binding) = oidc::random_token(32) else {
        return plain(StatusCode::SERVICE_UNAVAILABLE, "no randomness available");
    };
    let ask = query.ask.is_some();
    let authorization = state.provider.authorize(ask);
    if let Err(error) = state
        .sessions
        .begin(
            &authorization.state,
            authorization.verifier,
            authorization.nonce,
            ask,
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
    headers: HeaderMap,
    Query(query): Query<CallbackQuery>,
) -> Response {
    let clear = login_cookie(&state, String::new());
    let presented = jar.get(clear.name()).map(|c| c.value().to_owned());
    let jar = jar.remove(clear);
    (
        jar,
        finish_sign_in(&state, query, presented.as_deref(), &headers).await,
    )
        .into_response()
}

/// The browser's address, when it is one.
fn address(headers: &HeaderMap) -> Option<String> {
    let sent = headers.get(BROWSER_ADDRESS)?.to_str().ok()?;
    sent.parse().ok().map(|address: IpAddr| address.to_string())
}

/// Has the member API put `event` (`sign_in`, `sign_out`, `sign_out_idle`) of `token`'s staff member in the audit record. The person does
/// not wait for it; one that is not written is an error in the log, and the issuer's own events still hold the sign-in.
fn note(state: &AppState, token: String, event: &'static str, headers: &HeaderMap) {
    let Ok(target) = state.config.listing_base.join("v1/staff/sessions") else {
        return;
    };
    let mut request = state
        .http
        .post(target)
        .bearer_auth(token)
        .json(&serde_json::json!({ "event": event }));
    if let Some(address) = address(headers) {
        request = request.header(STAFF_ADDRESS, address);
    }
    tokio::spawn(async move {
        if let Err(error) = request
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
        {
            tracing::error!(%error, event, "a staff session was not put on record");
        }
    });
}

async fn finish_sign_in(
    state: &AppState,
    query: CallbackQuery,
    presented: Option<&str>,
    headers: &HeaderMap,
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
        // The issuer's own session outlives this one, so it answers for someone who left long ago: ask them again.
        Err(oidc::OidcError::Stale) if !pending.asked => {
            return Redirect::to("/auth/login?ask=1").into_response();
        }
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
    note(state, session.access_token, "sign_in", headers);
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
    let (id, session, _) = live(state, headers).await?;
    Some((id, session))
}

/// The browser's session and how long it lives if the person does nothing more. One left unused goes on record as it is
/// found ended: an open screen asks at that moment by itself, a closed one when it is opened again.
async fn live(state: &AppState, headers: &HeaderMap) -> Option<(String, Session, Duration)> {
    let id = CookieJar::from_headers(headers)
        .get(SESSION_COOKIE)?
        .value()
        .to_owned();
    match state.sessions.get(&id).await {
        Ok((session, left)) => Some((id, session, left)),
        Err(ended) => {
            if let Some(ended) = ended {
                if let Some(token) = last_token(state, &ended).await {
                    note(state, token, "sign_out_idle", headers);
                }
            }
            None
        }
    }
}

/// A token of a session that is no longer stored, for the record of its end: an unused session outlives its access token.
async fn last_token(state: &AppState, ended: &Session) -> Option<String> {
    if ended.access_remaining() > REFRESH_MARGIN {
        return Some(ended.access_token.clone());
    }
    let refresh_token = ended.refresh_token.as_deref()?;
    match state.provider.refresh(&state.http, refresh_token).await {
        Ok(tokens) => Some(tokens.access_token),
        Err(error) => {
            tracing::error!(%error, "the end of an unused session was not put on record");
            None
        }
    }
}

/// The person did something on the screen. Only this keeps a session from ending unused: the screens also ask by
/// themselves, and no such request is the person's.
async fn active(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some((id, session)) = current(&state, &headers).await else {
        return plain(StatusCode::UNAUTHORIZED, "not signed in");
    };
    if !csrf_ok(&state, &headers, &session) {
        return plain(StatusCode::FORBIDDEN, "missing or wrong CSRF token");
    }
    if let Err(error) = state.sessions.touch(&id).await {
        tracing::error!(%error, "a use of a session was not stored");
        return plain(StatusCode::SERVICE_UNAVAILABLE, "try again");
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn logout(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some((id, session)) = current(&state, &headers).await else {
        return plain(StatusCode::UNAUTHORIZED, "not signed in");
    };
    if !csrf_ok(&state, &headers, &session) {
        return plain(StatusCode::FORBIDDEN, "missing or wrong CSRF token");
    }
    if let Ok(token) = access_token(&state, &id, &session).await {
        note(&state, token, "sign_out", &headers);
    }
    {
        // Not while a refresh is storing its tokens, which would bring the session back.
        let _turn = state.refreshing.lock().await;
        state.sessions.remove(&id).await;
    }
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
    let Some((_, session, left)) = live(&state, &headers).await else {
        return plain(StatusCode::UNAUTHORIZED, "not signed in");
    };
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({
            "sub": session.identity.sub,
            "name": session.identity.name,
            "email": session.identity.email,
            "csrf": session.csrf,
            "ends_in_seconds": left.as_secs(),
        })),
    )
        .into_response()
}

/// Why a session has no access token to relay with.
enum NoToken {
    /// The session is over: sign in again.
    Ended,
    /// The account holds no role of the platform's project: what every relayed route asks for.
    NoRole,
    /// The issuer could not answer; the session stays and the request may be tried again.
    Unavailable,
}

/// The session's access token as its account stands now: refreshed first when it is about to
/// expire, no longer stands, or names other roles than the account holds.
async fn access_token(
    state: &Arc<AppState>,
    id: &str,
    session: &Session,
) -> Result<String, NoToken> {
    let token = if session.access_remaining() > REFRESH_MARGIN {
        session.access_token.clone()
    } else {
        refresh(state, id, None).await?
    };
    match state.provider.standing(&state.http, &token).await {
        Ok(Some(roles)) if roles.is_empty() => Err(NoToken::NoRole),
        Ok(Some(roles)) if roles == oidc::issued_roles(&token) => Ok(token),
        // An account turned off has its refresh refused, which ends the session; a token another
        // request's refresh replaced finds the new one.
        Ok(_) => refresh(state, id, Some(token)).await,
        Err(error) => {
            tracing::warn!(%error, "the issuer did not say what a token stands for");
            Err(NoToken::Unavailable)
        }
    }
}

/// Refreshes in a task of its own: a browser that leaves mid-refresh drops its request, and with it
/// the new refresh token the issuer has already put in the old one's place.
async fn refresh(
    state: &Arc<AppState>,
    id: &str,
    rejected: Option<String>,
) -> Result<String, NoToken> {
    let (state, id) = (state.clone(), id.to_owned());
    tokio::spawn(async move { refreshed(&state, &id, rejected.as_deref()).await })
        .await
        .unwrap_or(Err(NoToken::Unavailable))
}

/// Refreshes the session, one request at a time: a refresh token works once. A token that is not
/// `rejected` and has time left is used as it is.
async fn refreshed(state: &AppState, id: &str, rejected: Option<&str>) -> Result<String, NoToken> {
    let _turn = state.refreshing.lock().await;
    let (session, _) = state.sessions.get(id).await.map_err(|_| NoToken::Ended)?;
    if rejected != Some(session.access_token.as_str())
        && session.access_remaining() > REFRESH_MARGIN
    {
        return Ok(session.access_token);
    }
    let refresh_token = session.refresh_token.as_deref().ok_or(NoToken::Ended)?;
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
            Ok(token)
        }
        Err(error @ OidcError::RefreshRefused(_)) => {
            // During a release two servers run: the other one may have spent the token first.
            if let Ok((latest, _)) = state.sessions.get(id).await {
                if latest.access_token != session.access_token {
                    return Ok(latest.access_token);
                }
            }
            tracing::warn!(%error, "the session ends");
            state.sessions.remove(id).await;
            Err(NoToken::Ended)
        }
        Err(error) => {
            tracing::warn!(%error, "refresh failed; the session stays");
            Err(NoToken::Unavailable)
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
    let origin = state.config.foundation_base.clone();
    relay(&state, request, &origin, "catalog/v1", relay::allowed).await
}

/// The staff data catalog: the same relay, to Foundation's data catalog API.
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
    let origin = state.config.foundation_base.clone();
    relay(
        &state,
        request,
        &origin,
        "data-catalog/v1",
        relay::data_catalog_allowed,
    )
    .await
}

/// Listing review: the same relay, to the listing API through the API edge.
async fn listing_route(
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
    let origin = state.config.listing_base.clone();
    relay(&state, request, &origin, "v1", relay::listing_allowed).await
}

/// The terms versions: the same relay, to the member API through the API edge (`listing_base` is that edge, which
/// routes each service's paths), so staff read the past, current and announced versions.
async fn member_route(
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
    let origin = state.config.listing_base.clone();
    relay(&state, request, &origin, "v1", relay::member_allowed).await
}

/// A browser request to relay.
struct Relayed {
    path: String,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
}

/// Relays an allow-listed request to `<origin>/<base>/<path>` with the session's token.
async fn relay(
    state: &Arc<AppState>,
    request: Relayed,
    origin: &Url,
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
    let token = match access_token(&state, &id, &session).await {
        Ok(token) => token,
        Err(NoToken::Ended) => {
            return plain(StatusCode::UNAUTHORIZED, "session expired; sign in again");
        }
        Err(NoToken::NoRole) => {
            return plain(StatusCode::FORBIDDEN, "this account holds no role here");
        }
        Err(NoToken::Unavailable) => {
            return plain(
                StatusCode::SERVICE_UNAVAILABLE,
                "sign-in is unavailable; try again",
            );
        }
    };
    let Ok(mut target) = origin.join(&format!("{base}/{path}")) else {
        return plain(StatusCode::BAD_REQUEST, "malformed path");
    };
    target.set_query(uri.query());
    let mut request = state
        .http
        .request(method, target)
        .bearer_auth(token)
        .body(body.to_vec());
    if let Some(address) = address(&headers) {
        request = request.header(STAFF_ADDRESS, address);
    }
    // If-Match carries the listing version a transition applies to (412 when it moved).
    for name in [header::CONTENT_TYPE.as_str(), "idempotency-key", "if-match"] {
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
