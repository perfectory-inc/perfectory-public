//! The factory points (`sync-factory-points`): every registered factory as a point of its parcel with the industry it
//! reports, nationwide (`factory_points_sync.sql`).
//!
//! The customers' edition is given them as the finished answer of every point, `GET /v1/factories/points`, and the counts
//! of the regions, which the data API answers `GET /v1/industries/regions` from (`edition_tables`). Anyone may read what
//! they hold: no company's name, and a size band, not a number of workers. A run gives one when a table it is read from
//! moved or other code reads it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context as _};
use foundation_contracts::factories::{FactoryPoints, Industry};
use foundation_publisher_core::serving_store::edition_of;
use foundation_publisher_silver::duckdb::Connection;
use foundation_publisher_silver::duckdb_parquet_stage::{
    table_at, with_contract_columns, DuckDbParquetStage, LakehouseRead,
};
use foundation_serving_files::datasets;
use foundation_shared_kernel::{industry_codes::industry_codes, settings};
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};
use serde_json::json;

use crate::{
    edition_tables::{self, Behind, Count, Says, Table, WHOLE},
    gold_versions_commit::code_version,
    gold_versions_support::contract as table_contract,
    search_index_contract::{copy_pin, index_contract, IndexContract, WORK_ENV},
};

const POINTS_SQL: &str = include_str!("factory_points_sync.sql");

/// The tables they are read from; the registry's snapshot also says which edition the points are of.
fn inputs(contract: &IndexContract) -> [&str; 3] {
    [
        &contract.parcels.registry,
        &contract.factories,
        &contract.parcels.markers,
    ]
}

/// What the customers' edition is given: the counts, for the edition `in_service`, and the points, which hold
/// the parcels' numbers, for the `registry`'s.
fn tables<'a>(
    contract: &'a IndexContract,
    in_service: &'a str,
    registry: &'a str,
) -> Vec<Table<'a>> {
    let count = |what: &str, of, factories: &str| Count {
        what: what.to_owned(),
        of,
        query: format!("SELECT coalesce(sum(factory_count), 0) FROM point_factories{factories}"),
    };
    vec![
        Table {
            dataset: datasets::FACTORY_REGION,
            edition: in_service,
            of: vec![&contract.factories, &contract.parcels.markers],
            from: Vec::new(),
            counts: Vec::new(),
            // Those whose address says no region are under a code of none.
            says: Says::Rows(
                WHOLE,
                "SELECT coalesce(code, '0000000000') AS key, unknown_industry::BIGINT AS unknown_industry, \
                        unplaced::BIGINT AS unplaced FROM factory_regions ORDER BY key"
                    .to_owned(),
            ),
        },
        Table {
            dataset: datasets::FACTORY_POINTS,
            edition: registry,
            of: inputs(contract).to_vec(),
            from: Vec::new(),
            counts: vec![
                count("factories", &contract.factories, ""),
                count(
                    "factories at a point",
                    &contract.parcels.markers,
                    " WHERE pnu IS NOT NULL",
                ),
            ],
            says: Says::Answers(answer),
        },
    ]
}

/// Leaves in `folder` the one answer of every point.
fn answer(connection: &Connection, folder: &Path) -> anyhow::Result<()> {
    let codes = industry_codes()?;
    let mut points = FactoryPoints::default();
    let mut statement = connection.prepare(
        "SELECT industry, lon, lat, pnu, size, factories, in_complex FROM factory_points \
         ORDER BY industry NULLS FIRST, pnu, size, in_complex",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(code) = row.get::<_, Option<String>>(0)? {
            if points
                .industries
                .last()
                .is_none_or(|last| last.code != code)
            {
                let name = codes.codes.get(&code);
                let name = name.with_context(|| format!("no industry {code}"))?.clone();
                points.industries.push(Industry { code, name });
            }
        }
        let industry = i32::try_from(points.industries.len())? - 1;
        points.industry.push(industry);
        points.lon.push(row.get(1)?);
        points.lat.push(row.get(2)?);
        points.pnu.push(row.get(3)?);
        points.size.push(row.get(4)?);
        points.count.push(row.get(5)?);
        points.in_complex.push(row.get(6)?);
    }
    edition_tables::finish(folder, "all", &points)
}

/// Gives the edition its tables where they are behind what they are read from.
///
/// # Errors
/// A setting is missing, the lakehouse or the work store refuses, or there would be no point, or fewer factories or fewer
/// of them at a point than the gate allows beside the edition's.
pub async fn run() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let mut heads = BTreeMap::new();
    for table in inputs(&contract) {
        heads.insert(
            table.to_owned(),
            copy_pin(&catalog, table, "factory points").await?,
        );
    }
    let writer = edition_tables::writer().await?;
    let (in_service, registry) = (
        writer.in_service().await?,
        edition_of(heads[&contract.parcels.registry]),
    );
    let behind = tables(&contract, &in_service, &registry);
    let behind = Behind::of(&writer, behind, &heads, &code_version()?).await?;
    if behind.is_empty() {
        println!("factory-points {}", json!({"heads": heads}));
        return edition_tables::unchanged(json!({"heads": heads}));
    }
    let work = settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from);
    let told = {
        let duck = DuckDbParquetStage::open_reading_lakehouse(&work, &LakehouseRead::from_env()?)?;
        let connection = duck.connection();
        let pinned = |table: &str| -> anyhow::Result<String> {
            let head = heads
                .get(table)
                .with_context(|| format!("{table} is not pinned"))?;
            let at = table_at(table, lakehouse_infrastructure::SnapshotPin::head(*head))?;
            with_contract_columns(connection, table_contract(table)?, &at)
        };
        leave(connection, &contract, &pinned)?;
        behind.spool(connection, &work)?
    };
    let told = told.put(&writer).await?;
    let summary = json!({"heads": heads, "edition": told});
    println!("factory-points {summary}");
    foundation_publisher_core::pipes::outcome("changed", Some(&summary));
    Ok(())
}

/// Leaves what the queries of [`tables`] read, each of [`inputs`] read through the reference `source` gives.
///
/// # Errors
/// An input is not of its contract's shape, or no factory stands at a point.
fn leave(
    connection: &Connection,
    contract: &IndexContract,
    source: &dyn Fn(&str) -> anyhow::Result<String>,
) -> anyhow::Result<()> {
    let current = |table: &str, columns: &str, filter: &str| -> anyhow::Result<String> {
        Ok(table_contract(table)?
            .current_rows_sql_template()
            .with_context(|| format!("{table} keeps no versions per key"))?
            .replace(CURRENT_ROWS_COLUMNS, columns)
            .replace(CURRENT_ROWS_SOURCE, &source(table)?)
            .replace(CURRENT_ROWS_FILTER, filter))
    };
    let known = industry_codes()?
        .of_length(5)
        .map(|(code, _)| format!("('{code}')"))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE point_industries AS SELECT * FROM (VALUES {known}) AS t(code); \
         CREATE OR REPLACE TEMP TABLE point_register AS {factories};",
        factories = current(
            &contract.factories,
            "place_id, legal_dong_code, in_complex, factory_count, worker_count, industry_codes_json",
            "TRUE",
        )?,
    ))?;
    let points = current(
        &contract.parcels.markers,
        "place_id, pnu, marker_lat, marker_lon",
        "place_id IN (SELECT place_id FROM point_register)",
    )?;
    connection
        .execute_batch(&POINTS_SQL.replace("@points@", &points))
        .context("the factory points were not written")?;
    let is_empty: bool =
        connection.query_row("SELECT count(*) = 0 FROM factory_points", [], |row| {
            row.get(0)
        })?;
    ensure!(!is_empty, "no registered factory stands at a point");
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use flate2::read::GzDecoder;
    use foundation_publisher_silver::duckdb_parquet_stage::create_contract_table;
    use serde_json::Value;

    use super::*;
    use crate::edition_tables::tests::given;

    /// Each of the inputs, empty, in `connection`, and the name it is read by.
    fn empty_inputs(
        connection: &Connection,
        contract: &IndexContract,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        inputs(contract)
            .into_iter()
            .map(|table| {
                let name = format!("points_{}", table.replace('.', "_"));
                create_contract_table(connection, table_contract(table)?, &name)?;
                Ok((table.to_owned(), name))
            })
            .collect()
    }

    /// Factories on p1, p2 and p3 and on no parcel; p3 has no marker, and no factory stands on p9.
    fn register(
        connection: &Connection,
        contract: &IndexContract,
        names: &BTreeMap<String, String>,
    ) -> anyhow::Result<()> {
        connection.execute_batch(&format!(
            "INSERT INTO {markers} BY NAME SELECT *, 36.1235 AS marker_lat, 1 AS version_seq FROM (VALUES \
               ('9999910100100010000', 'p1', 127.1231), ('9999910100100020000', 'p2', 127.1232), \
               ('9999910100100090000', 'p9', 127.1239)) AS t(pnu, place_id, marker_lon); \
             INSERT INTO {factories} BY NAME SELECT *, 1 AS version_seq FROM (VALUES \
               ('a', 'p1', '9999910100', true, 1, '[\"25922\"]', 9), \
               ('b', 'p1', '9999910100', true, 2, '[\"25922\"]', 3), \
               ('c', 'p2', '9999910100', false, 1, '[\"25922\",\"29293\"]', 300), \
               ('d', 'p1', '9999910100', true, 1, '[\"41999\"]', NULL), \
               ('e', 'p3', '9999910100', false, 1, '[\"29293\"]', 10), \
               ('f', NULL, '9999900000', false, 1, '[]', NULL), \
               ('g', NULL, NULL, false, 1, '[]', NULL)) \
               AS t(factory_id, place_id, legal_dong_code, in_complex, factory_count, industry_codes_json, worker_count);",
            markers = names[&contract.parcels.markers],
            factories = names[&contract.factories],
        ))?;
        Ok(())
    }

    /// A parcel's marker is found by its place: one that names none, as before its table is built again, is no point.
    #[tokio::test]
    async fn without_the_points_the_last_ones_had_the_last_ones_stay() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        let names = empty_inputs(&connection, &contract)?;
        register(&connection, &contract, &names)?;
        let source = |table: &str| Ok(names[table].clone());
        let leave = || leave(&connection, &contract, &source);
        let tables = || tables(&contract, "", "");
        leave()?;
        let edition = given(&connection, tables()).await?;
        edition.give(&connection, tables(), 2).await?;
        let markers = &names[&contract.parcels.markers];
        connection.execute_batch(&format!(
            "UPDATE {markers} SET place_id = NULL WHERE place_id <> 'p1';"
        ))?;
        leave()?;
        let refused = edition.give(&connection, tables(), 3).await;
        let refused = refused.expect_err("as many factories, and fewer of them at a point");
        let refused = format!("{refused:#}");
        assert!(refused.contains("4 factories at a point"), "{refused}");
        connection.execute_batch(&format!("UPDATE {markers} SET place_id = NULL;"))?;
        assert!(leave().is_err(), "no point at all");
        Ok(())
    }

    /// The points as one answer, the industries told once, and each region's counts under its code.
    #[tokio::test]
    async fn a_factory_is_a_point_of_its_parcel_under_each_industry_it_reports(
    ) -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        let names = empty_inputs(&connection, &contract)?;
        register(&connection, &contract, &names)?;
        leave(&connection, &contract, &|table| Ok(names[table].clone()))?;
        let tables = tables(&contract, "", "7");
        let editions: Vec<_> = tables
            .iter()
            .map(|table| (table.dataset, table.edition))
            .collect();
        let points = (datasets::FACTORY_POINTS, "7");
        assert_eq!(
            editions,
            [(datasets::FACTORY_REGION, ""), points],
            "the points name parcels"
        );
        let edition = given(&connection, tables).await?;
        let mut answer = String::new();
        let told = edition.answer(datasets::FACTORY_POINTS, "all").await?;
        GzDecoder::new(told.as_slice()).read_to_string(&mut answer)?;
        let codes = industry_codes()?.codes;
        assert_eq!(
            serde_json::from_str::<Value>(&answer)?,
            json!({
                "industries": [
                    {"code": "25922", "name": codes["25922"]},
                    {"code": "29293", "name": codes["29293"]},
                ],
                // A code the table does not hold is no industry.
                "industry": [-1, 0, 0, 1],
                "pnu": [
                    "9999910100100010000", "9999910100100010000",
                    "9999910100100020000", "9999910100100020000",
                ],
                "lon": [127.1231, 127.1231, 127.1232, 127.1232],
                "lat": [36.1235, 36.1235, 36.1235, 36.1235],
                "size": [0, 1, 4, 4],
                "count": [1, 3, 1, 1],
                "in_complex": [true, true, false, false],
            })
        );
        let counts = ["key", "unknown_industry", "unplaced"];
        assert_eq!(
            edition.rows(datasets::FACTORY_REGION, &counts).await?,
            ["0000000000 1 1", "9999900000 1 1", "9999910100 1 1"]
        );
        Ok(())
    }
}
