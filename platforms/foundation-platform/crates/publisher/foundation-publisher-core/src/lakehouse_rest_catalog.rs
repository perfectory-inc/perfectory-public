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
        let session = self.manager.catalog_session(client, props).await?;
        let _ = self.kept.set(Arc::clone(&session));
        Ok(session)
    }
}
