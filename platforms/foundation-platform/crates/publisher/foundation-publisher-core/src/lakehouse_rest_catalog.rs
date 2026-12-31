//! The lakehouse's Iceberg REST catalog as iceberg-rust opens it from its own properties, writing
//! through `OpenDAL`, and the catalog's own authentication session for the calls
//! iceberg-rust has no public API for.

use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};

use anyhow::{ensure, Context};
use async_trait::async_trait;
use iceberg::{Catalog, CatalogBuilder};
use iceberg_catalog_rest::{
    AuthManager, AuthSession, HttpClient, HttpRequest, OAuth2Manager, RestCatalogBuilder,
};

use crate::lakehouse_role::{storage, RoleSession};

/// The REST catalog `properties` name, in iceberg-rust's own keys (`uri`, `warehouse`, `token`, or
/// `credential` with `oauth2-server-uri` and `scope`, or `rest.sigv4-enabled` with its signing name and
/// Region, and `s3.*` settings). With no `s3.*` key a
/// table's files are reached with the credential the catalog vends for that table on load; a key
/// given here wins over the vended one (iceberg-catalog-rest 0.11 `load_table` lays these
/// properties over the table's config), so a vending catalog is opened with none. A signed catalog's
/// files are opened by the role that signs.
///
/// # Errors
/// Returns the catalog's refusal of the configuration.
pub async fn open(properties: HashMap<String, String>) -> anyhow::Result<Arc<dyn Catalog>> {
    Ok(open_with_session(properties).await?.0)
}

/// [`open`], and the catalog's own authentication session.
///
/// The catalog authenticates with iceberg-catalog-rest's `OAuth2` manager, which takes the `token`,
/// or the `credential` with its `oauth2-server-uri` and `scope`, from `properties` as the
/// property-built one does; or, where `properties` ask for signed requests, with the task's role.
///
/// # Errors
/// As [`open`], and refuses a `credential` without its `oauth2-server-uri` and a signature without its
/// name or Region.
pub async fn open_with_session(
    properties: HashMap<String, String>,
) -> anyhow::Result<(Arc<dyn Catalog>, CatalogSession)> {
    ensure!(
        !properties.contains_key("credential") || properties.contains_key("oauth2-server-uri"),
        "a catalog credential needs its oauth2-server-uri"
    );
    let signing = RoleSession::asked_by(&properties).await?;
    opened(properties, signing).await
}

/// The catalog of `properties`, its requests signed by `signing` when there is one.
pub(crate) async fn opened(
    properties: HashMap<String, String>,
    signing: Option<RoleSession>,
) -> anyhow::Result<(Arc<dyn Catalog>, CatalogSession)> {
    let uri = properties.get("uri").cloned().unwrap_or_default();
    let client = asking_again(&uri)?;
    let signs = signing
        .clone()
        .map(|signing| Arc::new(signing) as Arc<dyn AuthSession>);
    let kept = Arc::new(signs.map_or_else(OnceLock::new, OnceLock::from));
    let catalog = RestCatalogBuilder::default()
        .with_client(client)
        .with_storage_factory(storage(signing.as_ref().map(|signing| &signing.role)))
        .with_auth_manager(KeptSession {
            kept: Arc::clone(&kept),
            signing,
        })
        .load("lakehouse", properties)
        .await
        .context("failed to open the lakehouse REST catalog")?;
    let catalog: Arc<dyn Catalog> = Arc::new(catalog);
    let session = CatalogSession {
        kept,
        catalog: Arc::clone(&catalog),
        uri,
    };
    Ok((catalog, session))
}

/// How long one catalog call may take, its asking again included.
///
/// Lakekeeper ends every request itself at 30 s (`LAKEKEEPER__MAX_REQUEST_TIME`, its default), so a
/// slow commit gets the catalog's own answer long before this; it ends only a call whose answer will
/// never come, and is longer than three asks of 30 s.
const CATALOG_CALL_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);

/// The catalog's HTTP client: a read that got no answer, or one that may pass ([`may_pass`]), is
/// asked again, up to twice.
///
/// iceberg-rust asks once, and a load that has computed for an hour then fails on one 503 (Lakekeeper
/// answers it when its authorizer misses its deadline). A commit is never sent again: whether a
/// failed one landed is the caller's to find out.
///
/// It is asked at once: reqwest's retries have no pause (0.13.5), and iceberg-rust takes no other client.
/// The wait that grows, with jitter, is the lane step's own retry (contract `collect.step_retry`).
///
/// # Errors
/// Returns a `uri` that names no host.
pub fn asking_again(uri: &str) -> anyhow::Result<reqwest::Client> {
    let host = reqwest::Url::parse(uri)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .context("the catalog's uri names no host")?;
    let policy = reqwest::retry::for_host(host).classify_fn(|answer| {
        if answer.method().is_safe() && answer.status().is_none_or(may_pass) {
            answer.retryable()
        } else {
            answer.success()
        }
    });
    Ok(reqwest::Client::builder()
        .retry(policy)
        .timeout(CATALOG_CALL_LIMIT)
        .build()?)
}

/// Whether the catalog may answer the same read otherwise a moment later: a 5xx, or a 412.
///
/// Lakekeeper answers a table's load 412 (`ShortTermCredentialError`) when R2 did not give the table's
/// short-lived credential, a 502 of Cloudflare's included. No read here states a precondition, so a
/// 412 to one means nothing else.
fn may_pass(status: reqwest::StatusCode) -> bool {
    status.is_server_error() || status == reqwest::StatusCode::PRECONDITION_FAILED
}

/// The catalog's own authentication session.
///
/// It attaches the process's token of the catalog's client ([`TOKENS`]), or signs with the task's role, for the
/// catalog's calls and for the ones this repository makes itself (refs, the catalog's prefix).
#[derive(Clone, Debug)]
pub struct CatalogSession {
    kept: Arc<OnceLock<Arc<dyn AuthSession>>>,
    catalog: Arc<dyn Catalog>,
    uri: String,
}

impl CatalogSession {
    /// Authenticates `request`, whole, as the session does the catalog's own: nothing of it may change afterwards,
    /// since a signature is of all of it.
    ///
    /// # Errors
    /// Returns the session's failure to authenticate (its token endpoint's refusal), and refuses a session that
    /// attaches nothing: a catalog opened with neither a token, a credential nor a role.
    pub async fn authorize(&self, request: &mut reqwest::Request) -> anyhow::Result<()> {
        if self.kept.get().is_none() {
            // iceberg-catalog-rest builds its session on the catalog's first call (RestClient::init),
            // before that call's request: any call makes it, whatever the call's own answer.
            let _ = self.catalog.list_namespaces(None).await;
        }
        let session = self
            .kept
            .get()
            .context("the catalog did not build its session")?;
        let whole = request.try_clone();
        let mut asked = HttpRequest::new(whole.context("a streamed call is not authenticated")?);
        session.authenticate(&mut asked).await?;
        ensure!(
            asked.headers().contains_key(reqwest::header::AUTHORIZATION),
            "the catalog session attaches no authorization"
        );
        request.headers_mut().clone_from(asked.headers());
        Ok(())
    }

    /// The process's fresh tokens, this session's among them, as a process it starts takes them
    /// ([`HANDED_TOKENS_ENV`]).
    ///
    /// # Errors
    /// Returns the session's failure to authenticate (its token endpoint's refusal).
    pub async fn handed_down(&self) -> anyhow::Result<HandedTokens> {
        // Any call makes the session exchange the token it lacks.
        let catalog = self.uri.parse().context("the catalog's uri")?;
        self.authorize(&mut reqwest::Request::new(reqwest::Method::GET, catalog))
            .await?;
        let tokens = TOKENS.lock().await;
        let now = chrono::Utc::now().timestamp();
        let mut value = serde_json::Map::new();
        let mut until: Option<i64> = None;
        for (key, (authorization, exp)) in tokens.iter().filter(|(_, (_, exp))| fresh(*exp, now)) {
            value.insert(
                key.clone(),
                serde_json::json!({ "authorization": authorization.to_str()?, "exp": exp }),
            );
            if let Some(exp) = exp {
                let stale = exp - RENEW_BEFORE_EXPIRY_SECONDS;
                until = Some(until.map_or(stale, |until| until.min(stale)));
            }
        }
        Ok(HandedTokens {
            value: serde_json::Value::Object(value).to_string(),
            until,
        })
    }
}

/// iceberg-catalog-rest's sessions of a catalog, both the `signing` one or else [`SharedSession`]s, keeping the
/// catalog one.
#[derive(Debug)]
struct KeptSession {
    kept: Arc<OnceLock<Arc<dyn AuthSession>>>,
    signing: Option<RoleSession>,
}

#[async_trait]
impl AuthManager for KeptSession {
    async fn init_session(
        &self,
        client: &HttpClient,
        props: &HashMap<String, String>,
    ) -> iceberg::Result<Box<dyn AuthSession>> {
        Ok(match &self.signing {
            Some(signing) => Box::new(signing.clone()),
            None => Box::new(SharedSession::new(client, props)),
        })
    }

    async fn catalog_session(
        &self,
        client: &HttpClient,
        props: &HashMap<String, String>,
    ) -> iceberg::Result<Arc<dyn AuthSession>> {
        let session: Arc<dyn AuthSession> = match &self.signing {
            Some(signing) => Arc::new(signing.clone()),
            None => Arc::new(SharedSession::new(client, props)),
        };
        let _ = self.kept.set(Arc::clone(&session));
        Ok(session)
    }
}

/// Seconds before its token's `exp` that a client's token is exchanged again.
const RENEW_BEFORE_EXPIRY_SECONDS: i64 = 120;

/// The process's token of each client (its token endpoint, client id and scope): the `Authorization`
/// header and the token's `exp`. Every catalog the process opens, and both sessions of each, attach
/// it until [`RENEW_BEFORE_EXPIRY_SECONDS`] before it expires, then one of them exchanges the
/// credential again.
///
/// Cognito bills every client-credentials token (about 0.00225 USD each). iceberg-catalog-rest 0.11
/// exchanges the credential in each session its `OAuth2` manager builds, and a catalog builds two
/// (the init and the catalog session); a lane that opened a catalog per table asked for two tokens
/// per table: 2,100 on 2026-12-09, 254 of them by the HUB family lane (`CloudTrail` `Token_POST`,
/// W121g). Its session also keeps its first token for good (scale-ledger S103; "TODO: Support automatic token
/// refreshing", `auth/oauth2.rs`), and a lane's token lives 60 minutes
/// (`lakekeeper-prod.contract.json` `lane_access_token_minutes`): a load longer than that failed its
/// commit with 401 (W121e, `parcel_boundaries_silver` 2026-12-03, after 61 minutes). A token that is
/// no JWT (a static one) has no `exp` and is kept. A process starts with the tokens its parent
/// handed down ([`HANDED_TOKENS_ENV`]).
static TOKENS: std::sync::LazyLock<
    tokio::sync::Mutex<HashMap<String, (reqwest::header::HeaderValue, Option<i64>)>>,
> = std::sync::LazyLock::new(|| {
    tokio::sync::Mutex::new(handed(
        foundation_shared_kernel::settings::one(HANDED_TOKENS_ENV)
            .ok()
            .flatten()
            .as_deref(),
    ))
});

/// The variable a process hands its tokens down in to the publisher processes it starts: a JSON
/// object of each client's key in [`TOKENS`] and its `authorization` header and `exp`. A child
/// asks its token endpoint for none while a handed token is fresh. `run-by-pnu-bake` starts every
/// step and every shard as a process of its own, and each asked Cognito for a token: 20 to 35 a run.
/// Of the 190 tokens of 2026-12-10 12-13Z, 164 were publisher processes' and 26 `DuckDB` stages'
/// (`CloudTrail` `Token_POST` by user agent, W136).
pub const HANDED_TOKENS_ENV: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_HANDED_TOKENS;

/// The tokens `value` hands down ([`HANDED_TOKENS_ENV`]): none from no value, or from one that is
/// not such an object, and the process exchanges its own.
fn handed(value: Option<&str>) -> HashMap<String, (reqwest::header::HeaderValue, Option<i64>)> {
    let Some(entries) = value.and_then(|value| {
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(value).ok()
    }) else {
        return HashMap::new();
    };
    entries
        .into_iter()
        .filter_map(|(key, token)| {
            let mut authorization =
                reqwest::header::HeaderValue::from_str(token.get("authorization")?.as_str()?)
                    .ok()?;
            authorization.set_sensitive(true);
            Some((
                key,
                (
                    authorization,
                    token.get("exp").and_then(serde_json::Value::as_i64),
                ),
            ))
        })
        .collect()
}

/// Whether a token that expires at `exp` is still attached at `now` (Unix seconds).
fn fresh(exp: Option<i64>, now: i64) -> bool {
    exp.is_none_or(|exp| now < exp - RENEW_BEFORE_EXPIRY_SECONDS)
}

/// A client's key in [`TOKENS`]: its token endpoint, its id and its scope.
fn client_key(token_uri: &str, client_id: &str, scope: &str) -> String {
    format!("{token_uri}\n{client_id}\n{scope}")
}

/// The process's token of a client while it is attached ([`TOKENS`]): its bearer value and the
/// seconds it stays attached. A `DuckDB` stage starts with it rather than asking the token endpoint
/// for one of its own (the iceberg extension's `TOKEN` with `EXPIRES_IN` beside the client, which
/// it asks only when that token expires or is refused). `None` when the process holds none, or
/// another call holds the store this instant: the stage asks its own, as before.
#[must_use]
pub fn kept_token(token_uri: &str, client_id: &str, scope: &str) -> Option<(String, i64)> {
    let tokens = TOKENS.try_lock().ok()?;
    kept(
        &tokens,
        &client_key(token_uri, client_id, scope),
        chrono::Utc::now().timestamp(),
    )
}

/// Keeps `bearer`, a token the process exchanged itself for the client, in [`TOKENS`], so the
/// catalogs it opens with that client attach it rather than ask the token endpoint again (the
/// Lakekeeper reconciler's management token: two tokens a run before, one per apply).
pub async fn keep_token(token_uri: &str, client_id: &str, scope: &str, bearer: &str) {
    if let Ok(mut authorization) =
        reqwest::header::HeaderValue::from_str(&format!("Bearer {bearer}"))
    {
        authorization.set_sensitive(true);
        let exp = token_expiry(&authorization);
        TOKENS.lock().await.insert(
            client_key(token_uri, client_id, scope),
            (authorization, exp),
        );
    }
}

fn kept(
    tokens: &HashMap<String, (reqwest::header::HeaderValue, Option<i64>)>,
    key: &str,
    now: i64,
) -> Option<(String, i64)> {
    let (authorization, exp) = tokens.get(key)?;
    let attached = (*exp)? - RENEW_BEFORE_EXPIRY_SECONDS - now;
    let bearer = authorization.to_str().ok()?.strip_prefix("Bearer ")?;
    (attached > 0).then(|| (bearer.to_owned(), attached))
}

/// The tokens a process hands down to one it starts ([`HANDED_TOKENS_ENV`]).
#[derive(Clone)]
pub struct HandedTokens {
    /// [`HANDED_TOKENS_ENV`]'s value.
    pub value: String,
    /// When (Unix seconds) the soonest of them stops being attached, so the parent hands down
    /// anew; `None` when none expires.
    pub until: Option<i64>,
}

impl HandedTokens {
    /// Whether every token in it is still attached now.
    #[must_use]
    pub fn is_fresh(&self) -> bool {
        self.until
            .is_none_or(|until| chrono::Utc::now().timestamp() < until)
    }
}

impl std::fmt::Debug for HandedTokens {
    // The value is the tokens themselves: never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HandedTokens")
    }
}

/// A catalog session attaching its client's token from [`TOKENS`].
struct SharedSession {
    client: HttpClient,
    props: HashMap<String, String>,
    /// The client's key in [`TOKENS`]; `None` for a catalog opened with a static token or none,
    /// which iceberg-catalog-rest's session attaches as it is.
    client_key: Option<String>,
}

impl SharedSession {
    fn new(client: &HttpClient, props: &HashMap<String, String>) -> Self {
        let client_key = props.get("credential").map(|credential| {
            let named = |key: &str| props.get(key).map_or("", String::as_str);
            let id = credential.split_once(':').map_or("", |(id, _)| id);
            client_key(named("oauth2-server-uri"), id, named("scope"))
        });
        Self {
            client: client.clone(),
            props: props.clone(),
            client_key,
        }
    }

    async fn exchanged(&self) -> iceberg::Result<Arc<dyn AuthSession>> {
        OAuth2Manager::new(String::new())
            .catalog_session(&self.client, &self.props)
            .await
    }
}

impl std::fmt::Debug for SharedSession {
    // The properties carry the client's credential: never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SharedSession")
    }
}

#[async_trait]
impl AuthSession for SharedSession {
    async fn authenticate(&self, request: &mut HttpRequest) -> iceberg::Result<()> {
        let Some(client_key) = &self.client_key else {
            return self.exchanged().await?.authenticate(request).await;
        };
        // The lock is held across an exchange: the process's other calls wait and reuse its token.
        let mut tokens = TOKENS.lock().await;
        let now = chrono::Utc::now().timestamp();
        let kept = tokens.get(client_key).filter(|(_, exp)| fresh(*exp, now));
        if let Some((authorization, _)) = kept {
            request
                .headers_mut()
                .insert(reqwest::header::AUTHORIZATION, authorization.clone());
            return Ok(());
        }
        self.exchanged().await?.authenticate(request).await?;
        if let Some(authorization) = request.headers().get(reqwest::header::AUTHORIZATION) {
            tokens.insert(
                client_key.clone(),
                (authorization.clone(), token_expiry(authorization)),
            );
        }
        Ok(())
    }
}

/// The `exp` claim of a `Bearer` JWT, read without verifying it (the catalog verifies it).
fn token_expiry(header: &reqwest::header::HeaderValue) -> Option<i64> {
    use base64::Engine as _;
    let token = header.to_str().ok()?.strip_prefix("Bearer ")?;
    let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(token.split('.').nth(1)?)
        .ok()?;
    serde_json::from_slice::<serde_json::Value>(&claims)
        .ok()?
        .get("exp")?
        .as_i64()
}

#[cfg(test)]
mod tests {
    use super::{
        asking_again, client_key, fresh, handed, keep_token, kept, kept_token, token_expiry,
        RENEW_BEFORE_EXPIRY_SECONDS,
    };

    /// The status a catalog that answers `first` once and 200 from then on gives one `method` call.
    async fn answered(method: reqwest::Method, first: u16) -> u16 {
        use wiremock::{matchers::any, Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(first))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        asking_again(&server.uri())
            .expect("a client")
            .request(method, server.uri())
            .send()
            .await
            .expect("an answer")
            .status()
            .as_u16()
    }

    #[tokio::test]
    async fn a_read_that_may_pass_is_asked_again_and_a_commit_never_is() {
        for passing in [412, 500, 502, 503, 504] {
            assert_eq!(answered(reqwest::Method::GET, passing).await, 200);
            assert_eq!(answered(reqwest::Method::HEAD, passing).await, 200);
            assert_eq!(answered(reqwest::Method::POST, passing).await, passing);
        }
        for refused in [400, 401, 403, 404, 409] {
            assert_eq!(answered(reqwest::Method::GET, refused).await, refused);
        }
    }

    #[tokio::test]
    async fn a_read_whose_connection_broke_is_asked_again_and_a_commit_never_is() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        for (method, asked) in [(reqwest::Method::GET, 2), (reqwest::Method::POST, 1)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("a port");
            let uri = format!("http://{}", listener.local_addr().expect("an address"));
            let server = tokio::spawn(async move {
                for call in 1..=asked {
                    let (mut socket, _) = listener.accept().await.expect("a call");
                    let _ = socket.read(&mut [0; 1024]).await;
                    // The first call's connection is closed unanswered.
                    if call > 1 {
                        let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";
                        socket.write_all(answer).await.expect("the answer");
                    }
                }
            });
            let answer = asking_again(&uri)
                .expect("a client")
                .request(method, &uri)
                .send()
                .await;
            assert_eq!(answer.is_ok(), asked == 2);
            server.await.expect("every call was made");
        }
    }

    #[tokio::test]
    async fn a_token_the_process_exchanged_itself_is_the_one_its_catalogs_attach() {
        use base64::Engine as _;
        let exp = chrono::Utc::now().timestamp() + 3600;
        let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::json!({ "exp": exp }).to_string());
        let jwt = format!("h.{claims}.s");
        let uri = "https://idp.example.invalid/token";
        keep_token(uri, "reconciler", "s", &jwt).await;
        let (bearer, attached) = kept_token(uri, "reconciler", "s").expect("kept");
        assert_eq!(bearer, jwt);
        assert!(attached > 3000);
    }

    #[test]
    fn a_stage_reads_the_process_s_token_of_its_client_while_it_is_attached() {
        let now = 1_764_774_000;
        let header = reqwest::header::HeaderValue::from_static;
        let tokens = std::collections::HashMap::from([
            (
                client_key("https://idp/token", "kept", "s"),
                (header("Bearer t.k.n"), Some(now + 600)),
            ),
            (
                client_key("https://idp/token", "stale", "s"),
                (
                    header("Bearer t.k.n"),
                    Some(now + RENEW_BEFORE_EXPIRY_SECONDS),
                ),
            ),
            (
                client_key("https://idp/token", "static", "s"),
                (header("Bearer t"), None),
            ),
        ]);
        let key = |id| client_key("https://idp/token", id, "s");
        assert_eq!(
            kept(&tokens, &key("kept"), now),
            Some(("t.k.n".to_owned(), 600 - RENEW_BEFORE_EXPIRY_SECONDS))
        );
        for none in ["stale", "static", "absent"] {
            assert_eq!(kept(&tokens, &key(none), now), None, "{none}");
        }
    }

    #[test]
    fn a_process_starts_with_the_tokens_its_parent_handed_down() {
        let tokens = handed(Some(
            r#"{"k":{"authorization":"Bearer a.b.c","exp":1764774000},"s":{"authorization":"Bearer t","exp":null}}"#,
        ));
        let (authorization, exp) = &tokens["k"];
        assert_eq!(authorization.to_str().ok(), Some("Bearer a.b.c"));
        assert!(authorization.is_sensitive());
        assert_eq!(*exp, Some(1_764_774_000));
        assert_eq!(tokens["s"].1, None);
        for unreadable in [None, Some(""), Some("[]"), Some(r#"{"k":{"exp":1}}"#)] {
            assert!(handed(unreadable).is_empty(), "{unreadable:?}");
        }
    }

    #[test]
    fn a_token_is_attached_until_shortly_before_it_expires() {
        let exp = 1_764_774_000;
        assert!(fresh(Some(exp), exp - RENEW_BEFORE_EXPIRY_SECONDS - 1));
        assert!(!fresh(Some(exp), exp - RENEW_BEFORE_EXPIRY_SECONDS));
        assert!(fresh(None, i64::MAX));
    }

    #[test]
    fn a_session_reads_its_tokens_expiry_from_the_jwt() {
        use base64::Engine as _;
        let claims =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"exp":1764774000}"#);
        let header = format!("Bearer e30.{claims}.c2ln")
            .parse()
            .expect("a header value");
        assert_eq!(token_expiry(&header), Some(1_764_774_000));
        let opaque = "Bearer not-a-jwt".parse().expect("a header value");
        assert_eq!(token_expiry(&opaque), None);
    }
}
