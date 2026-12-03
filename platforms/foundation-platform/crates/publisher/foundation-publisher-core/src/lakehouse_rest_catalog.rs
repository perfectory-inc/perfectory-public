//! The lakehouse's Iceberg REST catalog as iceberg-rust opens it from its own properties, writing
//! through `OpenDAL` (root ADR-0624), and the catalog's own authentication session for the calls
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
use iceberg_storage_opendal::OpenDalStorageFactory;

/// The REST catalog `properties` name, in iceberg-rust's own keys (`uri`, `warehouse`, `token`, or
/// `credential` with `oauth2-server-uri` and `scope`, and `s3.*` settings). With no `s3.*` key a
/// table's files are reached with the credential the catalog vends for that table on load; a key
/// given here wins over the vended one (iceberg-catalog-rest 0.11 `load_table` lays these
/// properties over the table's config), so a vending catalog is opened with none.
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
/// property-built one does.
///
/// # Errors
/// As [`open`], and refuses a `credential` without its `oauth2-server-uri`.
pub async fn open_with_session(
    properties: HashMap<String, String>,
) -> anyhow::Result<(Arc<dyn Catalog>, CatalogSession)> {
    ensure!(
        !properties.contains_key("credential") || properties.contains_key("oauth2-server-uri"),
        "a catalog credential needs its oauth2-server-uri"
    );
    let uri = properties.get("uri").cloned().unwrap_or_default();
    let kept = Arc::new(OnceLock::new());
    let catalog = RestCatalogBuilder::default()
        .with_storage_factory(Arc::new(OpenDalStorageFactory::S3 {
            customized_credential_load: None,
        }))
        .with_auth_manager(KeptSession {
            manager: OAuth2Manager::new(String::new()),
            kept: Arc::clone(&kept),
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

/// The catalog's own authentication session.
///
/// Its token is obtained and cached once, for the catalog's calls and for the ones this repository
/// makes itself (refs, the catalog's prefix).
#[derive(Clone, Debug)]
pub struct CatalogSession {
    kept: Arc<OnceLock<Arc<dyn AuthSession>>>,
    catalog: Arc<dyn Catalog>,
    uri: String,
}

impl CatalogSession {
    /// The `Authorization` header the session attaches.
    ///
    /// `None` when it attaches none: a catalog opened with neither a token nor a credential.
    ///
    /// # Errors
    /// Returns the session's failure to authenticate (its token endpoint's refusal).
    pub async fn authorization(&self) -> anyhow::Result<Option<reqwest::header::HeaderValue>> {
        if self.kept.get().is_none() {
            // iceberg-catalog-rest builds its session on the catalog's first call (RestClient::init),
            // before that call's request: any call makes it, whatever the call's own answer.
            let _ = self.catalog.list_namespaces(None).await;
        }
        let session = self
            .kept
            .get()
            .context("the catalog did not build its session")?;
        // shortcut: the session sees a GET of the catalog, not the call it authorizes; right for the
        // bearer session opened here, not for a signing one, which would need the call itself.
        let mut probe = HttpRequest::new(reqwest::Request::new(
            reqwest::Method::GET,
            self.uri.parse().context("the catalog's uri")?,
        ));
        session.authenticate(&mut probe).await?;
        Ok(probe.headers().get(reqwest::header::AUTHORIZATION).cloned())
    }
}

/// iceberg-catalog-rest's `OAuth2` manager, keeping the catalog session it builds.
#[derive(Debug)]
struct KeptSession {
    manager: OAuth2Manager,
    kept: Arc<OnceLock<Arc<dyn AuthSession>>>,
}

#[async_trait]
impl AuthManager for KeptSession {
    async fn init_session(
        &self,
        client: &HttpClient,
        props: &HashMap<String, String>,
    ) -> iceberg::Result<Box<dyn AuthSession>> {
        self.manager.init_session(client, props).await
    }

    async fn catalog_session(
        &self,
        client: &HttpClient,
        props: &HashMap<String, String>,
    ) -> iceberg::Result<Arc<dyn AuthSession>> {
        let session: Arc<dyn AuthSession> = Arc::new(RenewedSession {
            client: client.clone(),
            props: props.clone(),
            current: tokio::sync::Mutex::new(None),
        });
        let _ = self.kept.set(Arc::clone(&session));
        Ok(session)
    }
}

/// Seconds before its token's `exp` that a session is renewed.
const RENEW_BEFORE_EXPIRY_SECONDS: i64 = 120;

/// The catalog session, renewed before its token expires.
///
/// iceberg-catalog-rest 0.11's `OAuth2`
/// session keeps its first token for good ("TODO: Support automatic token refreshing",
/// `auth/oauth2.rs`) and a lane's token lives 60 minutes (`lakekeeper-prod.contract.json`
/// `lane_access_token_minutes`): a load longer than that failed its commit with 401 (W121e,
/// `parcel_boundaries_silver` 2026-12-03, after 61 minutes). A new manager holds no token, so its
/// session exchanges the credential again; a token that is no JWT (a static one) is never renewed.
struct RenewedSession {
    client: HttpClient,
    props: HashMap<String, String>,
    /// The session in use and its token's `exp` (Unix seconds), once its first call has read it.
    current: tokio::sync::Mutex<Option<(Arc<dyn AuthSession>, Option<i64>)>>,
}

impl std::fmt::Debug for RenewedSession {
    // The properties carry the client's credential: never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RenewedSession")
    }
}

#[async_trait]
impl AuthSession for RenewedSession {
    async fn authenticate(&self, request: &mut HttpRequest) -> iceberg::Result<()> {
        let mut current = self.current.lock().await;
        let now = chrono::Utc::now().timestamp();
        if current
            .as_ref()
            .is_none_or(|(_, exp)| exp.is_some_and(|exp| now >= exp - RENEW_BEFORE_EXPIRY_SECONDS))
        {
            let session = OAuth2Manager::new(String::new())
                .catalog_session(&self.client, &self.props)
                .await?;
            *current = Some((session, None));
        }
        let Some((session, exp)) = current.as_mut() else {
            unreachable!("set above");
        };
        session.authenticate(request).await?;
        if exp.is_none() {
            *exp = request
                .headers()
                .get(reqwest::header::AUTHORIZATION)
                .and_then(token_expiry);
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
    use super::token_expiry;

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
