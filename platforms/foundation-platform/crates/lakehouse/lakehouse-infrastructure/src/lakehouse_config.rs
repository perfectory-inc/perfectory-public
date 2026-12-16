//! Lakehouse catalog runtime configuration.
//!
//! The application layer depends on Iceberg REST catalog concepts. This module is the infra
//! boundary: the catalog's settings, declared as clap arguments the environment gives
//! (`foundation_shared_kernel::settings`, root ADR-0410 R1). A command flattens the parts it uses
//! ([`CatalogLocation`] once, and the token or client it reaches the catalog with).

use std::collections::BTreeMap;

use foundation_shared_kernel::settings::{self, non_blank};
use thiserror::Error;

const PROVIDER_ENV: &str = foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_PROVIDER;
const CATALOG_URI_ENV: &str = foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_URI;
const WAREHOUSE_ENV: &str = foundation_shared_kernel::settings::names::LAKEHOUSE_WAREHOUSE;
const TOKEN_ENV: &str = foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_WRITER_TOKEN;
/// The read-only catalog token (`foundation-platform-lakehouse-catalog-reader-prod`, root ADR-0247).
const READER_TOKEN_ENV: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_READER_TOKEN;

/// Default read-only Iceberg table used by live lakehouse smoke tests.
pub const DEFAULT_LAKEHOUSE_SMOKE_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_INDUSTRIAL_COMPLEXES.table_name;

/// Supported lakehouse catalog providers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LakehouseCatalogProvider {
    /// Cloudflare managed Apache Iceberg REST catalog for R2.
    R2DataCatalog,
    /// Generic Apache Iceberg REST catalog.
    IcebergRest,
}

impl LakehouseCatalogProvider {
    /// Parses a stable provider wire value.
    ///
    /// # Errors
    /// Returns `LakehouseCatalogConfigError::UnknownProvider` for unsupported values.
    pub fn from_wire(raw: &str) -> Result<Self, LakehouseCatalogConfigError> {
        match raw {
            "r2_data_catalog" => Ok(Self::R2DataCatalog),
            "iceberg_rest" => Ok(Self::IcebergRest),
            other => Err(LakehouseCatalogConfigError::UnknownProvider(
                other.to_owned(),
            )),
        }
    }

    /// Returns the stable provider wire value.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::R2DataCatalog => "r2_data_catalog",
            Self::IcebergRest => "iceberg_rest",
        }
    }
}

/// Runtime configuration for the lakehouse catalog adapter.
#[derive(Clone, Eq, PartialEq)]
pub struct LakehouseCatalogConfig {
    /// Catalog provider implementation selected for this environment.
    pub provider: LakehouseCatalogProvider,
    /// Iceberg REST catalog URI.
    pub catalog_uri: String,
    /// Iceberg warehouse name or URI, depending on the provider.
    pub warehouse: String,
    /// Optional bearer token or provider token used by the infra adapter.
    pub catalog_token: Option<String>,
}

/// Which catalog, where: what every reader and writer of it shares.
#[derive(clap::Args, Clone, Debug, Eq, PartialEq)]
pub struct CatalogLocation {
    /// The catalog provider (`r2_data_catalog`, `iceberg_rest`).
    #[arg(long = "lakehouse-catalog-provider", env = PROVIDER_ENV, value_parser = provider)]
    pub provider: LakehouseCatalogProvider,
    /// The Iceberg REST catalog URI.
    #[arg(long = "lakehouse-catalog-uri", env = CATALOG_URI_ENV, value_parser = non_blank)]
    pub catalog_uri: String,
    /// The warehouse name or URI.
    #[arg(long = "lakehouse-warehouse", env = WAREHOUSE_ENV, value_parser = non_blank)]
    pub warehouse: String,
}

fn provider(value: &str) -> Result<LakehouseCatalogProvider, String> {
    LakehouseCatalogProvider::from_wire(&non_blank(value)?).map_err(|error| error.to_string())
}

/// The catalog's writer token, where the catalog asks one.
#[derive(clap::Args, Clone, Default, Eq, PartialEq)]
pub struct CatalogWriterToken {
    /// The token.
    #[arg(long = "lakehouse-catalog-writer-token", env = TOKEN_ENV, value_parser = non_blank, hide_env_values = true)]
    pub writer_token: Option<String>,
}

/// The catalog's read-only token (root ADR-0247).
#[derive(clap::Args, Clone, Default, Eq, PartialEq)]
pub struct CatalogReaderToken {
    /// The token.
    #[arg(long = "lakehouse-catalog-reader-token", env = READER_TOKEN_ENV, value_parser = non_blank, hide_env_values = true)]
    pub reader_token: Option<String>,
}

/// The catalog with its writer token: what [`LakehouseCatalogConfig::from_env`] loads.
#[derive(clap::Args, Clone)]
pub struct LakehouseCatalogWriterSettings {
    #[command(flatten)]
    #[allow(missing_docs)]
    pub location: CatalogLocation,
    #[command(flatten)]
    #[allow(missing_docs)]
    pub token: CatalogWriterToken,
}

/// The catalog with its read-only token: what [`LakehouseCatalogConfig::reader_from_env`] loads.
#[derive(clap::Args, Clone)]
pub struct LakehouseCatalogReaderSettings {
    #[command(flatten)]
    #[allow(missing_docs)]
    pub location: CatalogLocation,
    #[command(flatten)]
    #[allow(missing_docs)]
    pub token: CatalogReaderToken,
}

impl LakehouseCatalogConfig {
    /// The writer token's name.
    pub const WRITER_TOKEN_ENV: &'static str = TOKEN_ENV;

    /// The read-only token's name: what a `DuckDB` read attaches the catalog with (`LakehouseRead`).
    pub const READER_TOKEN_ENV: &'static str = READER_TOKEN_ENV;

    /// The catalog at `location` with `token`, the writer's or the reader's.
    #[must_use]
    pub fn at(location: &CatalogLocation, token: Option<&str>) -> Self {
        Self {
            provider: location.provider,
            catalog_uri: location.catalog_uri.clone(),
            warehouse: location.warehouse.clone(),
            catalog_token: token.map(str::to_owned),
        }
    }

    /// The catalog with its writer token, from the environment ([`LakehouseCatalogWriterSettings`]).
    ///
    /// # Errors
    /// Returns `LakehouseCatalogConfigError::Settings` naming a setting that is missing or unusable.
    pub fn from_env() -> Result<Self, LakehouseCatalogConfigError> {
        let loaded: LakehouseCatalogWriterSettings = settings::from_env().map_err(refused)?;
        Ok(Self::at(
            &loaded.location,
            loaded.token.writer_token.as_deref(),
        ))
    }

    /// [`Self::from_env`] over a map of the same names.
    ///
    /// # Errors
    /// Returns `LakehouseCatalogConfigError::Settings` naming a setting that is missing or unusable.
    pub fn from_vars(vars: &BTreeMap<String, String>) -> Result<Self, LakehouseCatalogConfigError> {
        let loaded: LakehouseCatalogWriterSettings = settings::from_pairs(vars).map_err(refused)?;
        Ok(Self::at(
            &loaded.location,
            loaded.token.writer_token.as_deref(),
        ))
    }

    /// The catalog with the read-only token, for a reader that must never hold a write credential
    /// (the operations map, root ADR-0247). The writer token is not a fallback.
    ///
    /// # Errors
    /// Returns `LakehouseCatalogConfigError::Settings` naming a setting that is missing or unusable.
    pub fn reader_from_env() -> Result<Self, LakehouseCatalogConfigError> {
        let loaded: LakehouseCatalogReaderSettings = settings::from_env().map_err(refused)?;
        Ok(Self::at(
            &loaded.location,
            loaded.token.reader_token.as_deref(),
        ))
    }

    /// [`Self::reader_from_env`] over a map of the same names.
    ///
    /// # Errors
    /// Returns `LakehouseCatalogConfigError::Settings` naming a setting that is missing or unusable.
    pub fn reader_from_vars(
        vars: &BTreeMap<String, String>,
    ) -> Result<Self, LakehouseCatalogConfigError> {
        let loaded: LakehouseCatalogReaderSettings = settings::from_pairs(vars).map_err(refused)?;
        Ok(Self::at(
            &loaded.location,
            loaded.token.reader_token.as_deref(),
        ))
    }
}

#[allow(clippy::needless_pass_by_value)]
fn refused(error: clap::Error) -> LakehouseCatalogConfigError {
    LakehouseCatalogConfigError::Settings(settings::refusal(&error))
}

impl std::fmt::Debug for LakehouseCatalogConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let token = if self.catalog_token.is_some() {
            "<redacted>"
        } else {
            "<unset>"
        };

        f.debug_struct("LakehouseCatalogConfig")
            .field("provider", &self.provider)
            .field("catalog_uri", &self.catalog_uri)
            .field("warehouse", &self.warehouse)
            .field("catalog_token", &token)
            .finish()
    }
}

const CLIENT_ID_ENV: &str = foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_CLIENT_ID;
const CLIENT_SECRET_ENV: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_CLIENT_SECRET;
const CLIENT_TOKEN_URI_ENV: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_CLIENT_TOKEN_URI;
const CLIENT_SCOPE_ENV: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_CLIENT_SCOPE;
/// The lane's machine identity at the Lakekeeper catalog (root ADR-0624 §2).
///
/// It is an `OAuth2` client of the client-credentials flow, whose secret only that lane's role reads.
/// A run that holds one is in
/// Lakekeeper mode: the catalog is opened through iceberg-catalog-rest with it, table files are read
/// and written with the credentials the catalog vends on load, and no catalog token or static R2 key
/// may stand beside it (ADR-0624 P6, P7).
#[derive(Clone, Eq, PartialEq)]
pub struct LakehouseCatalogClient {
    /// The `OAuth2` client id (an identifier, not a secret).
    pub client_id: String,
    /// The client's secret.
    pub client_secret: String,
    /// The issuer's token endpoint.
    pub token_uri: String,
    /// The scope the catalog admits (`<resource server>/catalog`).
    pub scope: String,
}

/// The lane's catalog client settings (root ADR-0624 §2): all four or none.
#[derive(clap::Args, Clone, Default, Eq, PartialEq)]
pub struct CatalogClientSettings {
    /// The `OAuth2` client id.
    #[arg(long = "lakehouse-catalog-client-id", env = CLIENT_ID_ENV, value_parser = non_blank)]
    pub client_id: Option<String>,
    /// The client's secret.
    #[arg(long = "lakehouse-catalog-client-secret", env = CLIENT_SECRET_ENV, value_parser = non_blank, hide_env_values = true)]
    pub client_secret: Option<String>,
    /// The issuer's token endpoint.
    #[arg(long = "lakehouse-catalog-client-token-uri", env = CLIENT_TOKEN_URI_ENV, value_parser = non_blank)]
    pub token_uri: Option<String>,
    /// The scope the catalog admits.
    #[arg(long = "lakehouse-catalog-client-scope", env = CLIENT_SCOPE_ENV, value_parser = non_blank)]
    pub scope: Option<String>,
}

impl CatalogClientSettings {
    /// The client these settings hold; `None` when they hold none (a run on the current catalog).
    ///
    /// # Errors
    /// Returns `LakehouseCatalogConfigError::PartialClient` when some of the four are set and not all.
    pub fn client(&self) -> Result<Option<LakehouseCatalogClient>, LakehouseCatalogConfigError> {
        match (
            &self.client_id,
            &self.client_secret,
            &self.token_uri,
            &self.scope,
        ) {
            (None, None, None, None) => Ok(None),
            (Some(id), Some(secret), Some(uri), Some(scope)) => Ok(Some(LakehouseCatalogClient {
                client_id: id.clone(),
                client_secret: secret.clone(),
                token_uri: uri.clone(),
                scope: scope.clone(),
            })),
            (id, secret, uri, _) => Err(LakehouseCatalogConfigError::PartialClient(
                if id.is_none() {
                    CLIENT_ID_ENV
                } else if secret.is_none() {
                    CLIENT_SECRET_ENV
                } else if uri.is_none() {
                    CLIENT_TOKEN_URI_ENV
                } else {
                    CLIENT_SCOPE_ENV
                },
            )),
        }
    }
}

impl LakehouseCatalogClient {
    /// The client secret's variable, for a task definition that injects it from its secret store.
    pub const SECRET_ENV: &'static str = CLIENT_SECRET_ENV;

    /// The lane's catalog client from the environment ([`CatalogClientSettings`]); `None` when the run
    /// holds none (a run on the current catalog).
    ///
    /// # Errors
    /// Returns `LakehouseCatalogConfigError::PartialClient` when some of the four are set and not all,
    /// `Settings` when one is unusable.
    pub fn from_env() -> Result<Option<Self>, LakehouseCatalogConfigError> {
        settings::from_env::<CatalogClientSettings>()
            .map_err(refused)?
            .client()
    }

    /// [`Self::from_env`] over a map of the same names.
    ///
    /// # Errors
    /// Returns `LakehouseCatalogConfigError::PartialClient` when some of the four are set and not all,
    /// `Settings` when one is unusable.
    pub fn from_vars(
        vars: &BTreeMap<String, String>,
    ) -> Result<Option<Self>, LakehouseCatalogConfigError> {
        settings::from_pairs::<CatalogClientSettings>(vars)
            .map_err(refused)?
            .client()
    }
}

impl std::fmt::Debug for LakehouseCatalogClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LakehouseCatalogClient")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("token_uri", &self.token_uri)
            .field("scope", &self.scope)
            .finish()
    }
}

/// Lakehouse catalog configuration error.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum LakehouseCatalogConfigError {
    /// A setting is missing or unusable (`foundation_shared_kernel::settings::refusal`).
    #[error("lakehouse catalog settings: {0}")]
    Settings(String),

    /// Some of the catalog client's four variables are set and not all.
    #[error("the lakehouse catalog client is set in part: {0} is missing")]
    PartialClient(&'static str),

    /// The selected catalog provider is unsupported.
    #[error("unknown lakehouse catalog provider: {0}")]
    UnknownProvider(String),

    /// A live smoke table name is ambiguous or unsafe.
    #[error("invalid lakehouse smoke table name: {0}")]
    InvalidSmokeTableName(String),
}

/// Returns whether live lakehouse smoke tests should touch the configured catalog.
#[must_use]
pub fn live_lakehouse_smoke_enabled(value: Option<&str>) -> bool {
    matches!(value, Some("1"))
}

/// Validates a table name used by the read-only live smoke.
///
/// # Errors
/// Returns `LakehouseCatalogConfigError::InvalidSmokeTableName` for ambiguous path-like values.
pub fn validate_lakehouse_smoke_table_name(
    table_name: &str,
) -> Result<(), LakehouseCatalogConfigError> {
    if table_name.is_empty() {
        return Err(invalid_smoke_table_name("must not be empty"));
    }
    if table_name.trim() != table_name {
        return Err(invalid_smoke_table_name(
            "must not contain leading or trailing whitespace",
        ));
    }
    if table_name.starts_with('/') {
        return Err(invalid_smoke_table_name("must not be an absolute path"));
    }
    if table_name.contains('/') || table_name.contains('\\') || table_name.contains("..") {
        return Err(invalid_smoke_table_name(
            "must not contain path separators or traversal",
        ));
    }
    let parts = table_name.split('.').collect::<Vec<_>>();
    if parts.len() < 2 {
        return Err(invalid_smoke_table_name(
            "must include at least namespace and table",
        ));
    }
    if parts.iter().any(|part| part.is_empty()) {
        return Err(invalid_smoke_table_name(
            "must not contain empty namespace or table segments",
        ));
    }
    if parts
        .iter()
        .any(|part| !part.bytes().all(is_stable_identifier_byte))
    {
        return Err(invalid_smoke_table_name(
            "must use lowercase ASCII letters, digits, or underscores",
        ));
    }
    Ok(())
}

fn invalid_smoke_table_name(reason: &str) -> LakehouseCatalogConfigError {
    LakehouseCatalogConfigError::InvalidSmokeTableName(reason.to_owned())
}

const fn is_stable_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
}
