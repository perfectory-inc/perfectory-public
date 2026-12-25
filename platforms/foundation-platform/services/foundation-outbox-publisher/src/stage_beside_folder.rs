//! A load's rows beside those its dataset folder reads from the same object, until the folder takes the stage's place.
//!
//! The parcels a load finds follow the register it reads: an object read again after the register changed appends the rows
//! whose parcel moved. Those are told from the rows that changed otherwise.

use foundation_publisher_silver::{
    dataset_object::{LandedObject, ObjectDataset, ROWS},
    duckdb_parquet_stage::DuckDbParquetStage,
    silver_changes::{content_columns, removed, same, table_key},
};
use lakehouse_domain::LakehouseTableContract;
use serde_json::{json, Value};

/// The columns the place-identity resolver fills.
const PARCEL: [&str; 6] = [
    "pnu",
    "pnu_basis",
    "pnu_unresolved_reason",
    "register_pnu",
    "pnu_candidate_count",
    "legal_dong_code",
];

/// The rows `folder` reads from `object` beside `own`, the stage's rows of its table, which are the ones loaded: how many
/// only one of them holds, and of a table put on parcels, how many items stand on the same parcel, lost theirs, moved or
/// found one, by how each was found or why not. The parcels the folder asks about are on the stage.
///
/// # Errors
/// As [`ObjectDataset::read`].
pub(crate) fn beside_folder(
    stage: &DuckDbParquetStage,
    folder: &ObjectDataset,
    own: &str,
    object: LandedObject<'_>,
) -> anyhow::Result<Value> {
    let table = folder.contract();
    let placed = folder.names_a_parcel();
    let read = folder.read(stage, &object)?;
    let columns = table
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| !(placed && PARCEL.contains(name)))
        .collect::<Vec<_>>()
        .join(", ");
    let only = |of: &str, not_of: &str| -> anyhow::Result<i64> {
        Ok(stage.connection().query_row(
            &format!(
                "SELECT count(*) FROM (SELECT {columns} FROM {of} EXCEPT ALL SELECT {columns} FROM {not_of})"
            ),
            [],
            |row| row.get(0),
        )?)
    };
    let mut found = json!({
        "lines": read.lines, "lines_with_rows": read.lines_with_rows, "rows": read.rows, "whole": read.whole,
        "only_folder": only(ROWS, own)?, "only_stage": only(own, ROWS)?,
    });
    if placed {
        let same_dong = if table
            .columns
            .iter()
            .any(|column| column.name == "legal_dong_code")
        {
            "s.legal_dong_code IS NOT DISTINCT FROM f.legal_dong_code"
        } else {
            // The driver aborts the process on a column of no type.
            "CAST(NULL AS BOOLEAN)"
        };
        let parcels = stage
            .connection()
            .prepare(&format!(
                "SELECT CASE WHEN s.pnu IS NOT DISTINCT FROM f.pnu THEN 'same' WHEN f.pnu IS NULL THEN 'lost' \
                             WHEN s.pnu IS NULL THEN 'found' ELSE 'moved' END, \
                        coalesce(s.pnu_basis, s.pnu_unresolved_reason, '-'), \
                        coalesce(f.pnu_basis, f.pnu_unresolved_reason, '-'), \
                        {same_dong}, count(*) \
                 FROM {own} s JOIN {ROWS} f USING ({}) GROUP BY ALL ORDER BY ALL",
                table_key(table)?.join(", ")
            ))?
            .query_map([], |row| {
                Ok(json!({
                    "parcel": row.get::<_, String>(0)?, "stage": row.get::<_, String>(1)?,
                    "folder": row.get::<_, String>(2)?, "same_dong": row.get::<_, Option<bool>>(3)?,
                    "items": row.get::<_, i64>(4)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        found["parcels"] = json!(parcels);
    }
    Ok(found)
}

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

/// Made-up inputs of the two loads, for the test of each that runs every table through its statements.
#[cfg(test)]
pub(crate) mod synthetic {
    use std::{
        io::Write,
        path::{Path, PathBuf},
    };

    use anyhow::Context;
    use foundation_publisher_silver::{
        duckdb_parquet_stage::{create_contract_table, DuckDbParquetStage},
        place_identity_stage::reference_from_current,
    };
    use serde_json::{json, Value};

    /// The resolver's reference of one made-up 법정동 and the one building on its road.
    pub(crate) fn reference(stage: &DuckDbParquetStage) -> anyhow::Result<()> {
        create_contract_table(
            stage.connection(),
            &lakehouse_domain::SILVER_LEGAL_DONG_CODE_CURRENT,
            "codes",
        )?;
        stage.connection().execute_batch(
            "CREATE TEMP TABLE place_dong_names AS SELECT * FROM (VALUES ('9900000000', '합성도', '존재'), \
               ('9999910100', '합성도 가상시 가나동', '존재')) t(region_cd, full_name, status); \
             CREATE TEMP TABLE place_titles AS \
               SELECT '9999910100100070000' AS pnu, '합성도 가상시 가나대로 3' AS road_address_raw, true AS served; \
             CREATE TEMP TABLE place_official (pnu VARCHAR, served BOOLEAN, road_name VARCHAR, \
               road_main_no INTEGER, road_sub_no INTEGER);",
        )?;
        reference_from_current(stage.connection(), "codes")
    }

    /// Every parcel asked about is served.
    pub(crate) fn served(stage: &DuckDbParquetStage) -> anyhow::Result<()> {
        stage.connection().execute_batch(
            "CREATE OR REPLACE TEMP TABLE place_parcels AS SELECT pnu FROM place_asked",
        )?;
        Ok(())
    }

    /// The Bronze object of the lines of `fixture`, a file of the stages' own tests, in the one directory the stage opened
    /// under `parent` may read.
    pub(crate) fn landed(parent: &Path, fixture: &str) -> anyhow::Result<PathBuf> {
        let lines = std::fs::read(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../crates/publisher/foundation-publisher-silver/src")
                .join(fixture),
        )?;
        let stage = std::fs::read_dir(parent)?
            .next()
            .context("the stage's directory")??;
        let path = stage
            .path()
            .join(format!("{}.gz", fixture.replace('/', "_")));
        let mut gzip = flate2::write::GzEncoder::new(
            std::fs::File::create(&path)?,
            flate2::Compression::default(),
        );
        gzip.write_all(&lines)?;
        gzip.finish()?;
        Ok(path)
    }

    /// `found` of `table` unless its folder read the stage's rows, on the stage's parcels.
    pub(crate) fn difference(table: &str, found: &Value) -> Option<String> {
        let parcels = found["parcels"].as_array().is_none_or(|parcels| {
            !parcels.is_empty() && parcels.iter().all(|items| items["parcel"] == "same")
        });
        let same = found["only_folder"] == json!(0) && found["only_stage"] == json!(0) && parcels;
        (!same).then(|| format!("{table}: {found}"))
    }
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
