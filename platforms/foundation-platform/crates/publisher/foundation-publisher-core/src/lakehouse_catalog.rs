//! The lakehouse catalog a run opens, in the mode its environment names (root ADR-0624 P6, P7).
//!
//! A run that holds a Lakekeeper client (`LakehouseCatalogClient`, the lane's OAuth2 machine identity)
//! is in Lakekeeper mode: the catalog is iceberg-catalog-rest's, opened with that client, and every
//! table file is reached with the credential the catalog vends for that table on load. No catalog
//! token and no static storage key may stand beside it: a key set beside a vending catalog wins over
//! the vended one (iceberg-catalog-rest 0.11 `load_table` lays the properties over the table's config,
//! T8), so such a run refuses to start. A run without a client is on the current catalog, as before.

use std::{collections::HashMap, sync::Arc};

use anyhow::{ensure, Context};
use async_trait::async_trait;
use iceberg::{spec::TableMetadata, Catalog, ErrorKind, NamespaceIdent, TableIdent};
use lakehouse_domain::LakehouseError;
use lakehouse_infrastructure::{
    IcebergRestCatalog, LakehouseCatalogClient, LakehouseCatalogConfig, LakehouseCatalogProvider,
    TableMetadataSource,
};

/// The AWS SDKs' own key variables: any S3 client not told its credential picks them up, so a
/// Lakekeeper-mode run holds none of them.
pub const SDK_KEYS: &[&str] = &[
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
];

/// The lakehouse bucket's key pairs (`R2ObjectStorageConfig`), each with its session token and the
/// command that renews it: on AWS a lane's pair is the issuing function's short credential for its
/// Bronze prefixes (root ADR-0623), asked again before it expires (`credential_process`). A pair
/// without that command is refused in a Lakekeeper-mode run: a static key, and a session token
/// alone too, which expires within a long run (2026-12-02 00:23Z the ILIS rebuild's reader expired
/// after an hour and the run failed on its fifth pass, W109g).
pub const OBJECT_KEY_PAIRS: &[(&str, &str, &str)] = &[
    (
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_ACCESS_KEY_ID,
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SESSION_TOKEN,
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_CREDENTIAL_PROCESS,
    ),
    (
        foundation_shared_kernel::settings::names::LAKEHOUSE_READER_ACCESS_KEY_ID,
        foundation_shared_kernel::settings::names::LAKEHOUSE_READER_SESSION_TOKEN,
        foundation_shared_kernel::settings::names::LAKEHOUSE_READER_CREDENTIAL_PROCESS,
    ),
];

/// The header that asks a REST catalog for the table's own storage credential on load.
const ACCESS_DELEGATION_HEADER: &str = "header.X-Iceberg-Access-Delegation";

/// Refuses a run that holds a static or a one-shot key (root ADR-0624 §3-3: a job with a static R2
/// key does not start): any of [`SDK_KEYS`], or a pair of [`OBJECT_KEY_PAIRS`] without its renewing
/// command, with or without a session token. A Lakekeeper-mode run gives no key to the catalog or to `DuckDB`: table
/// files are reached with the credential the catalog vends; its own R2 client reaches Bronze with
/// the issuing function's short credential.
///
/// # Errors
/// Names the variables that are set.
pub fn refuse_static_keys(is_set: impl Fn(&str) -> bool) -> anyhow::Result<()> {
    let mut held: Vec<&str> = SDK_KEYS
        .iter()
        .copied()
        .filter(|name| is_set(name))
        .collect();
    held.extend(
        OBJECT_KEY_PAIRS
            .iter()
            .filter(|(key, _, process)| is_set(key) && !is_set(process))
            .map(|(key, _, _)| *key),
    );
    ensure!(
        held.is_empty(),
        "{held:?} set without the command that renews them: a run on the Lakekeeper catalog holds only vended credentials and short ones it renews"
    );
    Ok(())
}

/// The catalog's settings and, in Lakekeeper mode, the lane's client, as the environment names them.
#[derive(Clone, Debug)]
pub struct CatalogSettings {
    /// The catalog's URI, warehouse and provider (and, on the current catalog, its token).
    pub config: LakehouseCatalogConfig,
    /// The lane's Lakekeeper client; `None` on the current catalog.
    pub client: Option<LakehouseCatalogClient>,
}

/// Whether the process holds `name`, blank or not: a static key given beside Lakekeeper mode is refused
/// even when it is unusable.
fn is_set(name: &str) -> bool {
    !matches!(foundation_shared_kernel::settings::one(name), Ok(None))
}

impl CatalogSettings {
    /// Reads the writer's settings (`LakehouseCatalogConfig::from_env`) and the lane's client.
    ///
    /// # Errors
    /// Returns a missing or partial variable, and refuses Lakekeeper mode beside a catalog token, a
    /// provider other than `iceberg_rest` or a static storage key.
    pub fn from_env() -> anyhow::Result<Self> {
        Self::for_config(LakehouseCatalogConfig::from_env()?)
    }

    /// Reads the reader's settings (`LakehouseCatalogConfig::reader_from_env`) and the lane's client:
    /// in Lakekeeper mode the lane's grants, not a token, decide what it may read.
    ///
    /// # Errors
    /// As [`Self::from_env`].
    pub fn reader_from_env() -> anyhow::Result<Self> {
        Self::for_config(LakehouseCatalogConfig::reader_from_env()?)
    }

    /// `config` (a command's own choice of the writer's or the reader's settings) with the lane's
    /// client, as the environment names it.
    ///
    /// # Errors
    /// As [`Self::from_env`].
    pub fn for_config(config: LakehouseCatalogConfig) -> anyhow::Result<Self> {
        Self::checked(config, LakehouseCatalogClient::from_env()?, is_set)
    }

    /// The settings, held to Lakekeeper mode's rules when a client is present.
    ///
    /// # Errors
    /// As [`Self::from_env`].
    pub fn checked(
        config: LakehouseCatalogConfig,
        client: Option<LakehouseCatalogClient>,
        is_set: impl Fn(&str) -> bool,
    ) -> anyhow::Result<Self> {
        if client.is_some() {
            ensure!(
                config.provider == LakehouseCatalogProvider::IcebergRest,
                "a Lakekeeper client needs the iceberg_rest catalog provider, not {}",
                config.provider.wire_name()
            );
            ensure!(
                config.catalog_token.is_none(),
                "a Lakekeeper client and a catalog token are both set: the client is the run's only identity"
            );
            refuse_static_keys(is_set)?;
        }
        Ok(Self { config, client })
    }

    /// The iceberg-catalog-rest properties of this catalog. Lakekeeper mode: the client's credential,
    /// its token endpoint and scope, and vended credentials; no `s3.*` key. The current catalog: its
    /// token, and the storage settings `storage` gives (its static key pair).
    #[must_use]
    pub fn properties(&self, storage: &[(String, String)]) -> HashMap<String, String> {
        let mut properties = HashMap::from([
            ("uri".to_owned(), self.config.catalog_uri.clone()),
            ("warehouse".to_owned(), self.config.warehouse.clone()),
        ]);
        if let Some(client) = &self.client {
            properties.extend([
                (
                    "credential".to_owned(),
                    format!("{}:{}", client.client_id, client.client_secret),
                ),
                ("oauth2-server-uri".to_owned(), client.token_uri.clone()),
                ("scope".to_owned(), client.scope.clone()),
                (
                    ACCESS_DELEGATION_HEADER.to_owned(),
                    "vended-credentials".to_owned(),
                ),
            ]);
        } else {
            properties.extend(storage.iter().cloned());
            if let Some(token) = &self.config.catalog_token {
                properties.insert("token".to_owned(), token.clone());
            }
        }
        properties
    }

    /// The `IcebergRestCatalog` of these settings: on the current catalog its own HTTP client, in
    /// Lakekeeper mode one whose table loads come from iceberg-catalog-rest opened with the client.
    /// The one constructor of a run's catalog: the workspace's `clippy.toml` refuses
    /// `IcebergRestCatalog::new` anywhere else, since over the token configuration alone it asks
    /// Lakekeeper with no identity (root ADR-0624 P6).
    ///
    /// # Errors
    /// Returns the catalog's refusal of the configuration.
    #[allow(
        clippy::disallowed_methods,
        reason = "the one constructor: without a client the settings are the current catalog's token"
    )]
    pub async fn rest_catalog(&self) -> anyhow::Result<IcebergRestCatalog> {
        if self.client.is_none() {
            return Ok(IcebergRestCatalog::new(self.config.clone())?);
        }
        let (catalog, session) =
            crate::lakehouse_rest_catalog::open_with_session(self.properties(&[])).await?;
        Ok(IcebergRestCatalog::with_table_source(
            self.config.clone(),
            Arc::new(IcebergRustTables { catalog, session }),
        )?)
    }
}

/// A run's catalog token, handed down to the publisher processes it starts
/// ([`crate::lakehouse_rest_catalog::HANDED_TOKENS_ENV`]): one token for the run instead of one a
/// process. Renewed when it stops being attached; a process that outlives the one it was handed
/// asks its own, as does every process of a run that holds no client or could not open its session.
pub struct TokenHandover {
    session: Option<crate::lakehouse_rest_catalog::CatalogSession>,
    handed: tokio::sync::Mutex<Option<crate::lakehouse_rest_catalog::HandedTokens>>,
}

impl TokenHandover {
    /// The handover of `settings`' client; one that hands nothing down on the current catalog,
    /// whose token every process holds already.
    ///
    /// # Errors
    /// Returns the catalog's refusal of the configuration.
    pub async fn open(settings: &CatalogSettings) -> anyhow::Result<Self> {
        let session = if settings.client.is_some() {
            let (_, session) =
                crate::lakehouse_rest_catalog::open_with_session(settings.properties(&[])).await?;
            Some(session)
        } else {
            None
        };
        Ok(Self {
            session,
            handed: tokio::sync::Mutex::new(None),
        })
    }

    /// One that hands nothing down: each process asks its own token.
    #[must_use]
    pub fn none() -> Self {
        Self {
            session: None,
            handed: tokio::sync::Mutex::new(None),
        }
    }

    /// The variable and value to start a process with; `None` when there is nothing to hand down
    /// (no client, or the token endpoint refused: the process asks its own).
    pub async fn env(&self) -> Option<(&'static str, String)> {
        let session = self.session.as_ref()?;
        let mut handed = self.handed.lock().await;
        if !handed
            .as_ref()
            .is_some_and(crate::lakehouse_rest_catalog::HandedTokens::is_fresh)
        {
            *handed = session.handed_down().await.ok();
        }
        handed.as_ref().map(|tokens| {
            (
                crate::lakehouse_rest_catalog::HANDED_TOKENS_ENV,
                tokens.value.clone(),
            )
        })
    }
}

/// The run's catalog as its environment names it ([`CatalogSettings::from_env`]): in Lakekeeper mode
/// opened with the lane's client, whose grants decide what it reads (root ADR-0624 P6); on the
/// current catalog with its token. Every command opens its catalog here or through
/// [`CatalogSettings::rest_catalog`], never with `IcebergRestCatalog::new` over the token configuration
/// alone, which asks Lakekeeper with no identity (W129: the Gold builds and the by-PNU bake; #2256's
/// unit price build, 2026-12-11). The workspace's `clippy.toml` refuses that call.
///
/// # Errors
/// Returns a missing or refused setting, and the catalog's refusal of the configuration.
pub async fn catalog_from_env() -> anyhow::Result<IcebergRestCatalog> {
    CatalogSettings::from_env()?.rest_catalog().await
}

/// Load-table answers from iceberg-catalog-rest, in the REST specification's own shape.
pub struct IcebergRustTables {
    /// The catalog, opened with the lane's client.
    pub catalog: Arc<dyn Catalog>,
    /// The catalog's own session, whose authorization the client's own calls carry.
    pub session: crate::lakehouse_rest_catalog::CatalogSession,
}

impl std::fmt::Debug for IcebergRustTables {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IcebergRustTables")
    }
}

/// The declared table of `name` (a contract's, or a smoke copy's), for a name read at run time: a
/// lane's JSON, a pin's key, a versions pair. Any other name is refused.
///
/// # Errors
/// A name no contract declares.
pub fn contract_table(name: &str) -> anyhow::Result<lakehouse_domain::TableName> {
    lakehouse_domain::TableName::declared(name)
        .with_context(|| format!("{name} names no contract table"))
}

/// `namespace.table` as iceberg-rust's identifier.
///
/// # Errors
/// Refuses a name without a namespace or with an empty part.
pub fn table_ident(table_name: lakehouse_domain::TableName) -> anyhow::Result<TableIdent> {
    let (namespace, table) = table_name
        .rsplit_once('.')
        .with_context(|| format!("{table_name} names no namespace"))?;
    ensure!(
        !table.is_empty() && namespace.split('.').all(|part| !part.is_empty()),
        "invalid lakehouse table name: {table_name}"
    );
    Ok(TableIdent::new(
        NamespaceIdent::from_strs(namespace.split('.'))?,
        table.to_owned(),
    ))
}

#[async_trait]
impl TableMetadataSource for IcebergRustTables {
    async fn load_table(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<serde_json::Value>, LakehouseError> {
        let ident =
            table_ident(table_name).map_err(|error| LakehouseError::Upstream(error.to_string()))?;
        let table = match self.catalog.load_table(&ident).await {
            Ok(table) => table,
            Err(error) if error.kind() == ErrorKind::TableNotFound => return Ok(None),
            Err(error) => {
                return Err(LakehouseError::Upstream(format!(
                    "the catalog did not load {table_name}: {}",
                    error.kind()
                )))
            }
        };
        load_table_answer(table.metadata_location(), table.metadata())
            .map(Some)
            .map_err(|error| LakehouseError::Upstream(format!("{table_name}: {error}")))
    }

    async fn authorization(&self) -> Result<reqwest::header::HeaderValue, LakehouseError> {
        self.session
            .authorization()
            .await
            .map_err(|error| {
                LakehouseError::Upstream(format!(
                    "the catalog session did not authenticate: {error:#}"
                ))
            })?
            .ok_or_else(|| {
                LakehouseError::Upstream("the catalog session attaches no authorization".to_owned())
            })
    }
}

/// The REST specification's load-table answer (`metadata-location`, and the metadata as the
/// specification writes it) of iceberg-rust's loaded table.
///
/// # Errors
/// Returns the metadata's refusal to serialize.
pub fn load_table_answer(
    metadata_location: Option<&str>,
    metadata: &TableMetadata,
) -> anyhow::Result<serde_json::Value> {
    Ok(serde_json::json!({
        "metadata-location": metadata_location.unwrap_or_default(),
        "metadata": serde_json::to_value(metadata).context("the table's metadata does not serialize")?,
    }))
}

#[cfg(test)]
mod tests;
