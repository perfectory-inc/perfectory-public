//! The factory points' file (`sync-factory-points`): every registered factory as a point of its parcel with the industry
//! it reports, nationwide, a `DuckDB` file of its own in the work store, which the data API answers
//! `GET /v1/factories/points` and `GET /v1/industries/regions` from.
//!
//! Anyone may read what it holds: no company's name, and a size band, not a number of workers. A run writes it when a
//! table it is written from moved or a code change asks it whole (`factory_points_sync.sql`).
//!
//! The customers' edition is given the same as the finished answer of every point and the counts of the regions
//! (`edition_tables`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context as _};
use flate2::{write::GzEncoder, Compression};
use foundation_contracts::factories::{FactoryPoints, Industry};
use foundation_outbox::object_storage::FACTORY_POINTS;
use foundation_publisher_core::{code_change, serving_store::edition_of};
use foundation_publisher_silver::duckdb::Connection;
use foundation_publisher_silver::duckdb_parquet_stage::{
    table_at, with_contract_columns, DuckDbParquetStage, LakehouseRead,
};
use foundation_serving_files::datasets;
use foundation_shared_kernel::{industry_codes::industry_codes, settings};
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    edition_place::EditionPlace,
    edition_tables::{self, Behind, Says, Table, FILE, WHOLE},
    gold_versions_commit::code_version,
    gold_versions_support::contract as table_contract,
    search_name_index_sync::{
        beside_the_last, copy_pin, index_contract, serving_store, IndexContract, WORK_ENV,
    },
};

const POINTS_SQL: &str = include_str!("factory_points_sync.sql");

/// What the file's record says about it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PointsAbout {
    /// The points it holds.
    pub points: usize,
    /// The registered factories it is written from.
    factories: usize,
    /// Those of them no industry of the table is reported for, and those at no point.
    unknown_industry: usize,
    unplaced: usize,
    /// The snapshots it is written from, by table.
    heads: BTreeMap<String, i64>,
}

/// The tables it is written from; the registry's snapshot also says which edition it is of (`edition_place`).
fn inputs(contract: &IndexContract) -> [&str; 3] {
    [
        &contract.parcels.registry,
        &contract.factory_points.factories,
        &contract.parcels.markers,
    ]
}

/// What the customers' edition is given of the file: the counts, for the edition `in_service`, and the points, which hold
/// the parcels' numbers, for the `registry`'s.
fn tables<'a>(
    contract: &'a IndexContract,
    in_service: &'a str,
    registry: &'a str,
) -> Vec<Table<'a>> {
    let copy = &contract.factory_points;
    vec![
        Table {
            dataset: datasets::FACTORY_REGION,
            edition: in_service,
            of: vec![&copy.factories, &contract.parcels.markers],
            from: None,
            // Those whose address says no region are under a code of none.
            says: Says::Rows(
                WHOLE,
                format!(
                    "SELECT coalesce(code, '0000000000') AS key, unknown_industry::BIGINT AS unknown_industry, \
                            unplaced::BIGINT AS unplaced FROM {FILE}.{} ORDER BY key",
                    copy.regions_table
                ),
            ),
        },
        Table {
            dataset: datasets::FACTORY_POINTS,
            edition: registry,
            of: inputs(contract).to_vec(),
            from: None,
            says: Says::Answers(answer),
        },
    ]
}

/// Leaves in `folder` the one answer of every point.
fn answer(connection: &Connection, folder: &Path) -> anyhow::Result<()> {
    let (contract, codes) = (index_contract()?, industry_codes()?);
    let mut points = FactoryPoints::default();
    let mut statement = connection.prepare(&format!(
        "SELECT industry, lon, lat, pnu, size, factories, in_complex FROM {FILE}.{} \
         ORDER BY industry NULLS FIRST, pnu, size, in_complex",
        contract.factory_points.points_table
    ))?;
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
    let file = std::fs::File::create(folder.join("all"))?;
    let mut file = GzEncoder::new(file, Compression::best());
    serde_json::to_writer(&mut file, &points)?;
    file.finish()?;
    Ok(())
}

/// Writes the file, and gives the edition its tables, where they are behind what they are read from.
///
/// # Errors
/// A setting is missing, the lakehouse or the work store refuses, or the file would hold no point, or fewer factories
/// or fewer of them at a point than the last one allows.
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
    let place = EditionPlace::of(FACTORY_POINTS, heads[&contract.parcels.registry]).await?;
    let store = serving_store::<PointsAbout>(&[], place.own.clone()).await?;
    let last = store.record().await?;
    let is_last = !code_change::whole(code_change::rebuild()?.as_deref())
        && last.as_ref().is_some_and(|last| last.about.heads == heads);
    let writer = edition_tables::writer().await?;
    let (in_service, registry) = (
        writer.in_service().await?,
        edition_of(heads[&contract.parcels.registry]),
    );
    let behind = tables(&contract, &in_service, &registry);
    let behind = Behind::of(&writer, behind, &heads, &code_version()?).await?;
    if is_last && behind.is_empty() {
        println!("factory-points {}", json!({"heads": heads, "copy": null}));
        foundation_publisher_core::pipes::outcome("unchanged", Some(&json!({"heads": heads})));
        return Ok(());
    }
    let work = settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from);
    let path = work.join(&contract.serving_files.factory_points);
    let (about, told) = {
        let duck = DuckDbParquetStage::open_reading_lakehouse(&work, &LakehouseRead::from_env()?)?;
        let connection = duck.connection();
        let pinned = |table: &str| -> anyhow::Result<String> {
            let head = heads
                .get(table)
                .with_context(|| format!("{table} is not pinned"))?;
            let at = table_at(table, lakehouse_infrastructure::SnapshotPin::head(*head))?;
            with_contract_columns(connection, table_contract(table)?, &at)
        };
        let about = write_file(connection, &contract, &pinned, heads.clone(), &path)?;
        (about, behind.spool_of(connection, &path, &work)?)
    };
    let before = place.before(last.clone()).await?;
    let beside = held_to_the_last(&contract, &about, before.as_ref().map(|file| &file.about))?;
    let mut key = None;
    if !is_last {
        key = Some(store.publish(&path, about.clone(), last.as_ref()).await?);
        place.clear().await?;
    }
    let told = told.put(&writer).await?;
    let summary = json!({"about": about, "beside_the_last": beside, "copy": key, "edition": told});
    println!("factory-points {summary}");
    foundation_publisher_core::pipes::outcome("changed", Some(&summary));
    Ok(())
}

/// The factories of the file, and those of them at a point, beside the last file's ([`beside_the_last`]).
fn held_to_the_last(
    contract: &IndexContract,
    about: &PointsAbout,
    before: Option<&PointsAbout>,
) -> anyhow::Result<Value> {
    let placed = |about: &PointsAbout| about.factories - about.unplaced;
    beside_the_last(&[
        (
            "factories",
            contract.factory_points.factories.as_str(),
            about.factories,
            before.map(|before| before.factories),
        ),
        (
            "factories at a point",
            contract.parcels.markers.as_str(),
            placed(about),
            before.map(placed),
        ),
    ])
}

/// The file at `path`, each of [`inputs`] read through the reference `source` gives, `heads` their snapshots.
///
/// # Errors
/// An input is not of its contract's shape, or no factory stands at a point.
pub fn write_file(
    connection: &Connection,
    contract: &IndexContract,
    source: &dyn Fn(&str) -> anyhow::Result<String>,
    heads: BTreeMap<String, i64>,
    path: &Path,
) -> anyhow::Result<PointsAbout> {
    let copy = &contract.factory_points;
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
    let _ = std::fs::remove_file(path);
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE point_industries AS SELECT * FROM (VALUES {known}) AS t(code); \
         CREATE OR REPLACE TEMP TABLE point_register AS {factories}; \
         ATTACH '{path}' AS points_file;",
        factories = current(
            &copy.factories,
            "place_id, legal_dong_code, in_complex, factory_count, worker_count, industry_codes_json",
            "TRUE",
        )?,
        path = path.to_string_lossy().replace('\'', "''"),
    ))?;
    let sql = [
        (
            "@points@",
            current(
                &contract.parcels.markers,
                "place_id, pnu, marker_lat, marker_lon",
                "place_id IN (SELECT place_id FROM point_register)",
            )?,
        ),
        ("@points_table@", copy.points_table.clone()),
        ("@regions_table@", copy.regions_table.clone()),
    ]
    .iter()
    .fold(POINTS_SQL.to_owned(), |sql, (name, value)| {
        sql.replace(name, value)
    });
    connection
        .execute_batch(&sql)
        .context("the factory points were not written")?;
    let counted: [i64; 4] = connection.query_row(
        &format!(
            "SELECT (SELECT count(*) FROM points_file.{}), coalesce(sum(factory_count), 0)::BIGINT, \
               coalesce(sum(factory_count) FILTER (len(industries) = 0), 0)::BIGINT, \
               coalesce(sum(factory_count) FILTER (pnu IS NULL), 0)::BIGINT FROM point_factories",
            copy.points_table
        ),
        [],
        |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
    )?;
    connection.execute_batch(
        "DETACH points_file; DROP TABLE point_factories; DROP TABLE point_register;",
    )?;
    ensure!(counted[0] > 0, "no registered factory stands at a point");
    let [points, factories, unknown_industry, unplaced] = counted.map(usize::try_from);
    Ok(PointsAbout {
        points: points?,
        factories: factories?,
        unknown_industry: unknown_industry?,
        unplaced: unplaced?,
        heads,
    })
}

#[cfg(test)]
pub mod tests {
    use std::io::Read as _;

    use flate2::read::GzDecoder;
    use foundation_publisher_silver::duckdb_parquet_stage::create_contract_table;

    use super::*;
    use crate::edition_tables::tests::given;

    /// Each of the file's inputs, empty, in `connection`, and the name it is read by.
    pub fn empty_inputs(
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

    /// `rows` of the file, as one text a row.
    fn rows(path: &Path, sql: &str) -> anyhow::Result<Vec<String>> {
        Ok(Connection::open(path)?
            .prepare(sql)?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?)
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
            factories = names[&contract.factory_points.factories],
        ))?;
        Ok(())
    }

    /// A parcel's marker is found by its place: one that names none, as before its table is built again, is no point.
    #[test]
    fn without_the_points_the_last_file_had_the_last_file_stays() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        let names = empty_inputs(&connection, &contract)?;
        register(&connection, &contract, &names)?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("points.duckdb");
        let source = |table: &str| Ok(names[table].clone());
        let write = || write_file(&connection, &contract, &source, BTreeMap::new(), &path);
        let last = write()?;
        assert!(held_to_the_last(&contract, &last, Some(&last)).is_ok());
        let markers = &names[&contract.parcels.markers];
        connection.execute_batch(&format!(
            "UPDATE {markers} SET place_id = NULL WHERE place_id <> 'p1';"
        ))?;
        let refused = held_to_the_last(&contract, &write()?, Some(&last))
            .expect_err("as many factories, and fewer of them at a point")
            .to_string();
        assert!(refused.contains("4 factories at a point"), "{refused}");
        connection.execute_batch(&format!("UPDATE {markers} SET place_id = NULL;"))?;
        assert!(write().is_err(), "a file without a point");
        Ok(())
    }

    #[test]
    fn a_factory_is_a_point_of_its_parcel_under_each_industry_it_reports() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        let names = empty_inputs(&connection, &contract)?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("points.duckdb");
        let source = |table: &str| Ok(names[table].clone());
        let write = || write_file(&connection, &contract, &source, BTreeMap::new(), &path);
        assert!(write().is_err(), "a file without a point");
        register(&connection, &contract, &names)?;
        let about = write()?;
        assert_eq!(
            (
                about.points,
                about.factories,
                about.unknown_industry,
                about.unplaced
            ),
            (4, 8, 3, 3)
        );
        assert_eq!(
            rows(
                &path,
                "SELECT concat_ws(' ', coalesce(industry, '-'), pnu, lon, size, in_complex, factories) FROM factory_points"
            )?,
            [
                // A code the table does not hold is no industry.
                "- 9999910100100010000 127.1231 0 true 1",
                "25922 9999910100100010000 127.1231 1 true 3",
                "25922 9999910100100020000 127.1232 4 false 1",
                "29293 9999910100100020000 127.1232 4 false 1",
            ]
        );
        assert_eq!(
            rows(
                &path,
                "SELECT concat_ws(' ', coalesce(code, '-'), unknown_industry, unplaced) FROM factory_regions"
            )?,
            ["9999900000 1 1", "9999910100 1 1", "- 1 1"]
        );
        Ok(())
    }

    /// The points as one answer, the industries told once, and each region's counts under its code.
    #[tokio::test]
    async fn the_edition_is_given_what_the_file_holds() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        let names = empty_inputs(&connection, &contract)?;
        register(&connection, &contract, &names)?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("points.duckdb");
        let source = |table: &str| Ok(names[table].clone());
        write_file(&connection, &contract, &source, BTreeMap::new(), &path)?;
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
        let edition = given(&connection, tables, Some(&path)).await?;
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
