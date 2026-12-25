//! What the changed rows of a table put on parcels changed by.
//!
//! The parcels a load finds follow the register it reads: an object read again after the register changed appends the rows
//! whose parcel moved. Those are told from the rows that changed otherwise.

use foundation_publisher_silver::{
    duckdb_parquet_stage::DuckDbParquetStage,
    silver_changes::{content_columns, removed, same, table_key},
};
use lakehouse_domain::LakehouseTableContract;

/// The columns the place-identity resolver fills.
pub(crate) const PARCEL: [&str; 5] = [
    "pnu",
    "pnu_basis",
    "pnu_unresolved_reason",
    "pnu_candidate_count",
    "legal_dong_code",
];

/// Of the rows `changes` holds, those that changed in more than their parcel, a new key's and a marker's among them.
///
/// `changes` is what a compare of `silver_changes` left, beside the current rows it compared with (`<changes>_current`).
///
/// # Errors
/// The table keeps no newest row per key, or `DuckDB` fails the read.
pub(crate) fn beyond_the_parcel(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    changes: &str,
) -> anyhow::Result<i64> {
    let mut compared = table_key(contract)?;
    compared.extend(content_columns(contract)?);
    compared.retain(|name| !PARCEL.contains(name));
    Ok(stage.connection().query_row(
        &format!(
            "SELECT count(*) FROM {changes} s WHERE {} OR NOT EXISTS (SELECT 1 FROM {changes}_current c WHERE {})",
            removed(contract),
            same(&compared)
        ),
        [],
        |row| row.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use foundation_publisher_silver::duckdb_parquet_stage::{
        create_contract_table, DuckDbParquetStage,
    };

    use super::beyond_the_parcel;
    use crate::silver_load_lane::contract;

    #[test]
    fn a_row_whose_parcel_alone_moved_is_told_from_the_others() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(directory.path())?;
        let table = contract("silver.court_auction_item")?;
        let rows = |name: &str, values: &str| -> anyhow::Result<()> {
            let columns = table
                .columns
                .iter()
                .map(|column| match column.name {
                    "court_office_code" => "'B999999' AS court_office_code".to_owned(),
                    "property_seq" | "item_seq" => format!("1 AS {}", column.name),
                    "case_no" | "sale_place" | "pnu" | "row_state" => column.name.to_owned(),
                    other => format!("NULL AS {other}"),
                })
                .collect::<Vec<_>>()
                .join(", ");
            create_contract_table(stage.connection(), table, name)?;
            stage.connection().execute_batch(&format!(
                "INSERT INTO {name} BY NAME SELECT {columns} FROM (VALUES {values}) t(case_no, sale_place, pnu, row_state)"
            ))?;
            Ok(())
        };
        rows(
            "changes_current",
            "('moved', 'a', '1', NULL), ('other', 'a', '1', NULL), ('left', 'a', '1', NULL)",
        )?;
        rows(
            "changes",
            "('moved', 'a', '2', NULL), ('other', 'b', '2', NULL), ('left', 'a', '1', 'removed'), ('new', 'a', NULL, NULL)",
        )?;
        assert_eq!(beyond_the_parcel(&stage, table, "changes")?, 3);
        Ok(())
    }
}
