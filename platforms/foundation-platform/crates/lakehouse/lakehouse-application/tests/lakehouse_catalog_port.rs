//! Contract tests for the provider-neutral lakehouse catalog port.

use async_trait::async_trait;
use lakehouse_application::ports::{
    LakehouseCatalog, LakehouseTableMetadata, LakehouseTableSnapshot,
};
use lakehouse_domain::{
    LakehouseError, LakehouseTableContract, SILVER_INDUSTRIAL_COMPLEXES,
    SILVER_INDUSTRIAL_COMPLEX_BOUNDARIES,
};
use uuid::Uuid;

struct RecordingLakehouseCatalog;

#[async_trait]
impl LakehouseCatalog for RecordingLakehouseCatalog {
    async fn ensure_table(
        &self,
        contract: &'static LakehouseTableContract,
    ) -> Result<LakehouseTableSnapshot, LakehouseError> {
        Ok(LakehouseTableSnapshot {
            table_name: contract.table_name.as_str().to_owned(),
            snapshot_id: "123456789".to_owned(),
            metadata_location: "r2://foundation-platform-lakehouse/metadata/metadata.json"
                .to_owned(),
        })
    }

    async fn get_current_snapshot(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<LakehouseTableSnapshot>, LakehouseError> {
        Ok(Some(LakehouseTableSnapshot {
            table_name: table_name.to_string(),
            snapshot_id: "123456789".to_owned(),
            metadata_location: "r2://foundation-platform-lakehouse/metadata/metadata.json"
                .to_owned(),
        }))
    }

    async fn get_table_metadata(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<LakehouseTableMetadata>, LakehouseError> {
        Ok(Some(LakehouseTableMetadata {
            table_name: table_name.to_string(),
            table_uuid: Uuid::parse_str("2f7bf2d1-3e08-4d1a-936e-556d8ebfd055")
                .map_err(|error| LakehouseError::Persistence(error.to_string()))?,
            current_snapshot_id: Some(123_456_789),
            snapshot_ids: vec![123_456_788, 123_456_789],
            metadata_location: "r2://foundation-platform-lakehouse/metadata/metadata.json"
                .to_owned(),
        }))
    }
}

#[tokio::test]
async fn port_ensures_table_from_static_lakehouse_contract() -> Result<(), LakehouseError> {
    let catalog = RecordingLakehouseCatalog;

    let snapshot = catalog.ensure_table(&SILVER_INDUSTRIAL_COMPLEXES).await?;

    assert_eq!(snapshot.table_name, "silver.industrial_complex");
    assert_eq!(snapshot.snapshot_id, "123456789");
    assert!(snapshot.metadata_location.starts_with("r2://"));
    Ok(())
}

#[tokio::test]
async fn port_names_iceberg_snapshot_without_cloudflare_specific_fields(
) -> Result<(), LakehouseError> {
    let catalog = RecordingLakehouseCatalog;

    let snapshot = catalog
        .get_current_snapshot(SILVER_INDUSTRIAL_COMPLEX_BOUNDARIES.table_name)
        .await?
        .ok_or_else(|| {
            LakehouseError::Persistence("test catalog returned no snapshot".to_owned())
        })?;

    assert_eq!(snapshot.table_name, "silver.industrial_complex_boundary");
    assert!(!snapshot.metadata_location.contains("cloudflare"));
    Ok(())
}
