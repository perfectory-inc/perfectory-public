//! Outbound ports owned by the Lakehouse application capability.

use async_trait::async_trait;
use foundation_shared_kernel::ids::ComplexId;
use lakehouse_domain::{IndustrialComplexGoldPointer, LakehouseError, LakehouseTableContract};
use uuid::Uuid;

use crate::PublishIndustrialComplexGoldPointerCommand;

/// Read-only access to published industrial-complex Gold pointers.
#[async_trait]
pub trait IndustrialComplexGoldPointerReader: Send + Sync {
    /// Lists Gold pointers for the requested industrial complexes.
    ///
    /// # Errors
    /// Returns `LakehouseError` when persistence access fails.
    async fn list_industrial_complex_gold_pointers(
        &self,
        complex_ids: &[ComplexId],
    ) -> Result<Vec<IndustrialComplexGoldPointer>, LakehouseError>;

    /// Loads the current Gold pointer for one industrial complex.
    ///
    /// # Errors
    /// Returns `LakehouseError` when persistence access fails.
    async fn find_industrial_complex_gold_pointer(
        &self,
        complex_id: ComplexId,
    ) -> Result<Option<IndustrialComplexGoldPointer>, LakehouseError>;
}

/// Atomic write boundary for industrial-complex Gold publication.
#[async_trait]
pub trait LakehousePublicationUnitOfWork: Send + Sync {
    /// Commits source lineage, file assets, the active pointer, and its outbox event together.
    ///
    /// # Errors
    /// Returns `LakehouseError` and rolls back every mutation when any step fails.
    async fn publish_industrial_complex_gold_pointer(
        &self,
        command: PublishIndustrialComplexGoldPointerCommand,
    ) -> Result<IndustrialComplexGoldPointer, LakehouseError>;
}

/// Current Iceberg snapshot metadata for a Lakehouse table.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LakehouseTableSnapshot {
    /// Fully qualified table name such as `silver.industrial_complex`.
    pub table_name: String,
    /// Iceberg snapshot id exposed by the catalog/query engine.
    pub snapshot_id: String,
    /// Provider-neutral metadata location, usually an R2 object URI or HTTPS URL.
    pub metadata_location: String,
}

/// Complete Iceberg table identity needed by provenance sealers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LakehouseTableMetadata {
    /// Fully qualified logical table name.
    pub table_name: String,
    /// Iceberg table UUID from the catalog metadata document.
    pub table_uuid: Uuid,
    /// Current snapshot id when the table currently selects one.
    pub current_snapshot_id: Option<i64>,
    /// Every snapshot id retained by the loaded Iceberg table metadata.
    pub snapshot_ids: Vec<i64>,
    /// Provider-neutral metadata location returned by the catalog.
    pub metadata_location: String,
}

/// Provider-neutral Iceberg catalog port used by Lakehouse application use cases.
#[async_trait]
pub trait LakehouseCatalog: Send + Sync {
    /// Ensures a Lakehouse table exists according to the static Foundation Platform contract.
    ///
    /// # Errors
    /// Returns `LakehouseError` when catalog access or table creation fails.
    async fn ensure_table(
        &self,
        contract: &'static LakehouseTableContract,
    ) -> Result<LakehouseTableSnapshot, LakehouseError>;

    /// Loads the current snapshot for a Lakehouse table.
    ///
    /// # Errors
    /// Returns `LakehouseError` when catalog access fails.
    async fn get_current_snapshot(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<LakehouseTableSnapshot>, LakehouseError>;

    /// Loads the table UUID and complete retained snapshot identity set.
    ///
    /// # Errors
    /// Returns `LakehouseError` when catalog access fails or required Iceberg identity metadata is
    /// missing.
    async fn get_table_metadata(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<LakehouseTableMetadata>, LakehouseError>;
}
