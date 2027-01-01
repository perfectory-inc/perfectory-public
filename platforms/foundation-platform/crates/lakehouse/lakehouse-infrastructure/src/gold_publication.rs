//! `PostgreSQL` industrial-complex Gold publication adapter.

mod row_mapping;
mod transaction;

use async_trait::async_trait;
use foundation_shared_kernel::ids::ComplexId;
use lakehouse_application::ports::{
    IndustrialComplexGoldPointerReader, LakehousePublicationUnitOfWork,
};
use lakehouse_application::PublishIndustrialComplexGoldPointerCommand;
use lakehouse_domain::{IndustrialComplexGoldPointer, LakehouseError};
use sqlx::PgPool;

use crate::postgres_error::map_sqlx;
use row_mapping::{row_to_gold_pointer, GOLD_POINTER_COLUMNS};

/// `PostgreSQL` reader for published industrial-complex Gold pointers.
pub struct PgIndustrialComplexGoldPointerReader {
    pool: PgPool,
}

impl PgIndustrialComplexGoldPointerReader {
    /// Creates a reader backed by the given `PostgreSQL` pool.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// `PostgreSQL` transaction boundary for industrial-complex Gold publication.
pub struct PgLakehousePublicationUnitOfWork {
    pool: PgPool,
}

impl PgLakehousePublicationUnitOfWork {
    /// Creates a unit of work backed by the given `PostgreSQL` pool.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl IndustrialComplexGoldPointerReader for PgIndustrialComplexGoldPointerReader {
    async fn list_industrial_complex_gold_pointers(
        &self,
        complex_ids: &[ComplexId],
    ) -> Result<Vec<IndustrialComplexGoldPointer>, LakehouseError> {
        if complex_ids.is_empty() {
            return Ok(Vec::new());
        }
        let complex_uuids = complex_ids
            .iter()
            .map(ComplexId::as_uuid)
            .collect::<Vec<_>>();
        let query = format!(
            "SELECT {GOLD_POINTER_COLUMNS}
             FROM catalog.industrial_complex_gold_pointer gp
             JOIN catalog.file_asset profile_file ON profile_file.id = gp.profile_file_asset_id
             LEFT JOIN catalog.file_asset spatial_file
                    ON spatial_file.id = gp.spatial_locator_file_asset_id
             WHERE gp.complex_id = ANY($1)
             ORDER BY gp.complex_id"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(query.as_str()))
            .bind(&complex_uuids)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;

        rows.iter().map(row_to_gold_pointer).collect()
    }

    async fn find_industrial_complex_gold_pointer(
        &self,
        complex_id: ComplexId,
    ) -> Result<Option<IndustrialComplexGoldPointer>, LakehouseError> {
        let query = format!(
            "SELECT {GOLD_POINTER_COLUMNS}
             FROM catalog.industrial_complex_gold_pointer gp
             JOIN catalog.file_asset profile_file ON profile_file.id = gp.profile_file_asset_id
             LEFT JOIN catalog.file_asset spatial_file
                    ON spatial_file.id = gp.spatial_locator_file_asset_id
             WHERE gp.complex_id = $1"
        );
        let row = sqlx::query(sqlx::AssertSqlSafe(query.as_str()))
            .bind(complex_id.as_uuid())
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;

        row.as_ref().map(row_to_gold_pointer).transpose()
    }
}

#[async_trait]
impl LakehousePublicationUnitOfWork for PgLakehousePublicationUnitOfWork {
    async fn publish_industrial_complex_gold_pointer(
        &self,
        command: PublishIndustrialComplexGoldPointerCommand,
    ) -> Result<IndustrialComplexGoldPointer, LakehouseError> {
        transaction::publish_industrial_complex_gold_pointer(&self.pool, command).await
    }
}
