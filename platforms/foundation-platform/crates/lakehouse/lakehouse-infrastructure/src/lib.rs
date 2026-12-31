//! Lakehouse persistence and provider adapters.

#![deny(missing_docs)]

mod gold_publication;
mod postgres_error;

/// When a current table never built may be built.
pub mod current_first_fill;

/// Provider-neutral Iceberg REST catalog adapter.
pub mod iceberg_rest_catalog;

/// Lakehouse catalog runtime configuration.
pub mod lakehouse_config;

/// Outbound HTTP error mapping for Lakehouse adapters.
pub mod outbound_http_error;

/// A snapshot read by id and what keeps it.
pub mod snapshot_pin;

pub use current_first_fill::{first_fill_max_history_rows, may_first_fill};
pub use gold_publication::{
    PgIndustrialComplexGoldPointerReader, PgLakehousePublicationUnitOfWork,
};
pub use iceberg_rest_catalog::{
    data_head, main_snapshot_history, rows_head, same_rows, AllowedTables, AllowedTablesSetting,
    IcebergRegisteredSnapshot, IcebergRestCatalog, IcebergSnapshotManifestList, IcebergSnapshotRef,
    IcebergSnapshotRefs, IcebergSnapshotRegistry, IcebergSnapshotSummary, IngestCommitLog,
    TableMetadataSource, ALLOWED_TABLES_ENV, COMPACTION_OPERATION, EDITION_KEY, NO_TABLES,
};
pub use lakehouse_config::{
    CatalogClientSettings, CatalogLocation, CatalogReaderToken, CatalogWriterToken,
    LakehouseCatalogClient, LakehouseCatalogConfig, LakehouseCatalogConfigError,
    LakehouseCatalogProvider, LakehouseCatalogReaderSettings, LakehouseCatalogWriterSettings,
};
pub use snapshot_pin::{KeptBy, ReaderTag, SnapshotPin};
