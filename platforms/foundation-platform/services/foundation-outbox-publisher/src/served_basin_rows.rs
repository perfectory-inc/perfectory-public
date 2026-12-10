// one-off: goes with the by-PNU publisher's `section_packs::takeover`, when the last served Gold has
// moved.
//! The served Basin table's rows of a takeover across catalogs (root ADR-0564 §6-5, 2026-12-10
//! addendum), read by the publisher's `DuckDB` for the by-PNU export's switch check
//! (`section_packs::BasinReader`): no new caller of the hand-written scan (root ADR-0559 §1). The
//! read lives here, not in the by-PNU lane crate, since a lane crate depends on the core alone (root
//! ADR-0200 §2).

use anyhow::{ensure, Context};
use foundation_outbox::object_storage::R2ObjectStorageConfig;
use foundation_publisher_by_pnu::building_by_pnu_serving_export::section_packs::BasinReader;
use foundation_publisher_silver::duckdb_parquet_stage::{
    object_secret_under, scan_shaped_select, DuckDbParquetStage, LakehouseRead,
};
use lakehouse_domain::{
    LakehouseTableContract, CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE,
};
use serde_json::{Map as JsonMap, Value as JsonValue};

/// The served Basin table's rows, read from the metadata file the resolver named, at the snapshot
/// the packs reflect. The lane's read pair reaches that table's own prefix alone (the credential
/// vendor's `basin_reads`), and the stage's secret is scoped to it.
pub(crate) struct ServedBasinRows;

impl BasinReader for ServedBasinRows {
    fn rows(
        &self,
        contract: &'static LakehouseTableContract,
        metadata_location: &str,
        snapshot: i64,
        prefix: Option<&str>,
    ) -> anyhow::Result<Vec<JsonMap<String, JsonValue>>> {
        let table_root = metadata_location
            .rsplit_once("/metadata/")
            .map(|(root, _)| format!("{root}/"))
            .with_context(|| format!("{metadata_location} is no table's metadata file"))?;
        ensure!(
            !metadata_location.contains('\'') && snapshot > 0,
            "{metadata_location} at snapshot {snapshot} cannot be named in a query"
        );
        let objects = R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("the served Basin table is read with the lane's read pair")?;
        let stage = DuckDbParquetStage::open_reading_lakehouse(
            &std::env::temp_dir(),
            &LakehouseRead::from_env()?,
        )?;
        stage
            .connection()
            .execute_batch(&object_secret_under(&objects, "basin_table", &table_root)?)
            .map_err(|_| anyhow::anyhow!("DuckDB refused the served Basin table's read pair"))?;
        let select =
            scan_shaped_select(contract, &relation(contract, metadata_location, snapshot))?;
        let query = match prefix {
            Some(prefix) => {
                ensure!(
                    prefix.bytes().all(|byte| byte.is_ascii_digit())
                        && contract.columns.iter().any(|column| column.name == "pnu"),
                    "the shard {prefix} cannot be kept of {}",
                    contract.table_name
                );
                format!("SELECT * FROM ({select}) WHERE pnu LIKE '{prefix}%'")
            }
            None => select,
        };
        stage
            .json_rows(&query)?
            .iter()
            .map(|row| {
                serde_json::from_str(row)
                    .context("DuckDB wrote a served Basin row that is no object")
            })
            .collect()
    }
}

/// The served table at `snapshot`; a table of row versions as its current rows, by its contract's
/// one rule (root ADR-0564 §4): the packs serve the current rows.
fn relation(contract: &LakehouseTableContract, metadata_location: &str, snapshot: i64) -> String {
    let scan = format!("iceberg_scan('{metadata_location}', snapshot_from_id := {snapshot})");
    match contract.current_rows_sql_template() {
        Some(template) => format!(
            "({})",
            template
                .replace(CURRENT_ROWS_COLUMNS, "*")
                .replace(CURRENT_ROWS_SOURCE, &scan)
                .replace(CURRENT_ROWS_FILTER, "TRUE")
        ),
        None => scan,
    }
}

#[cfg(test)]
mod tests {
    use super::relation;

    /// A served versions table is read as its current rows; a replaced table as its rows.
    #[test]
    fn a_served_versions_table_is_read_as_its_current_rows() {
        let tables = lakehouse_domain::by_pnu_kind_tables();
        let table = |name: &str| {
            tables
                .iter()
                .find(|contract| contract.table_name == name)
                .unwrap_or_else(|| panic!("{name} is a kind table"))
        };
        let location = "s3://lakehouse/tables/synthetic/metadata/00001.metadata.json";
        let versions = relation(table("gold.parcel_energy_use"), location, 7);
        assert!(versions.contains("rank() OVER (PARTITION BY"), "{versions}");
        assert!(
            versions.contains(&format!(
                "iceberg_scan('{location}', snapshot_from_id := 7)"
            )),
            "{versions}"
        );
        assert_eq!(
            relation(table("gold.parcel_energy"), location, 7),
            format!("iceberg_scan('{location}', snapshot_from_id := 7)")
        );
    }
}
