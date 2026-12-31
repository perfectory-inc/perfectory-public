//! The seam through which `IcebergRestCatalog`'s table loads come from another transport.

use std::sync::Arc;

use async_trait::async_trait;
use lakehouse_domain::LakehouseError;

use outbound_http_infrastructure::{redact_transport_error, AttemptError, OutboundHttpError};

use super::{
    IcebergRestCatalog, LoadTableResponse, ICEBERG_ACCESS_DELEGATION_HEADER,
    VENDED_CREDENTIALS_DELEGATION,
};
use crate::lakehouse_config::{LakehouseCatalogConfig, LakehouseCatalogProvider};

/// Where a table's load-table answer comes from when not from this client's own HTTP call.
///
/// It is the Lakekeeper catalog, opened through iceberg-catalog-rest with the lane's `OAuth2` client, or AWS
/// Glue's, opened with the task's role (the transport is iceberg-catalog-rest's, the surface stays this client's). The
/// publisher implements it (`foundation_publisher_core::lakehouse_catalog`); this crate stays free of
/// iceberg-rust.
#[async_trait]
pub trait TableMetadataSource: std::fmt::Debug + Send + Sync {
    /// The table's load-table answer as the REST specification writes it (an object with
    /// `metadata-location` and `metadata`); `None` when the catalog holds no such table.
    ///
    /// # Errors
    /// Returns `LakehouseError` when the catalog cannot be reached or refuses the call.
    async fn load_table(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<serde_json::Value>, LakehouseError>;

    /// Authenticates `request`, one of this client's own calls (the catalog's prefix, the ref commits
    /// iceberg-rust has no public call for), as the catalog's own session does.
    ///
    /// That is one token, cached and shared with the catalog's calls, or a signature of this very call: its method,
    /// address, headers and body are what is signed, so nothing of it changes afterwards.
    ///
    /// # Errors
    /// Returns `LakehouseError` when the session cannot authenticate or attaches nothing.
    async fn authorize(&self, request: &mut reqwest::Request) -> Result<(), LakehouseError>;
}

impl IcebergRestCatalog {
    /// A client whose table loads come from `source` (the catalog through
    /// iceberg-catalog-rest) instead of its own HTTP call; every reading method keeps its meaning,
    /// because the answer is the same load-table object.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the resilience-configured HTTP client cannot be built.
    pub fn with_table_source(
        config: LakehouseCatalogConfig,
        source: Arc<dyn TableMetadataSource>,
    ) -> Result<Self, LakehouseError> {
        let mut catalog = Self::build(config)?;
        catalog.source = Some(source);
        Ok(catalog)
    }

    /// Whether table loads come from a table source (the Lakekeeper catalog, AWS Glue). There a run holds only
    /// its lane's grants: it may read its inputs, not move their references, so the maintenance job
    /// keeps the input snapshots a build records (revision 2026-12-05).
    #[must_use]
    pub const fn has_table_source(&self) -> bool {
        self.source.is_some()
    }

    /// `request`, whole, with the catalog's headers. Every call this client makes itself goes through here last:
    /// its authorization is the table source's session (the catalog's own, which may sign the call) or else the
    /// configured token.
    pub(super) async fn with_catalog_headers(
        &self,
        mut request: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder, LakehouseError> {
        if self.config.provider == LakehouseCatalogProvider::R2DataCatalog {
            request = request.header(
                ICEBERG_ACCESS_DELEGATION_HEADER,
                VENDED_CREDENTIALS_DELEGATION,
            );
        }
        if let Some(source) = &self.source {
            let (client, whole) = request.build_split();
            let mut whole = whole.map_err(|error| {
                LakehouseError::Upstream(format!(
                    "a call to the catalog is not one: {}",
                    redact_transport_error(&error)
                ))
            })?;
            source.authorize(&mut whole).await?;
            return Ok(reqwest::RequestBuilder::from_parts(client, whole));
        }
        Ok(match &self.config.catalog_token {
            Some(token) => request.bearer_auth(token),
            None => request,
        })
    }

    /// [`Self::with_catalog_headers`] for one attempt of a retried call: a refused authorization ends it.
    pub(super) async fn attempt_headers(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder, AttemptError> {
        self.with_catalog_headers(request)
            .await
            .map_err(|error| AttemptError::Fatal(OutboundHttpError::new(error.to_string())))
    }
}

/// `table_name`'s load-table answer from `source`, read as this client reads its own.
pub(super) async fn load_from(
    source: &dyn TableMetadataSource,
    table_name: lakehouse_domain::TableName,
) -> Result<Option<LoadTableResponse>, LakehouseError> {
    source
        .load_table(table_name)
        .await?
        .map(|answer| {
            serde_json::from_value(answer).map_err(|error| {
                LakehouseError::Upstream(format!(
                    "the catalog's load-table answer for {table_name} is not one: {error}"
                ))
            })
        })
        .transpose()
}
