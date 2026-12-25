//! The facilities' file (`sync-nearby-facilities`): what may be near a parcel, nationwide, a `DuckDB` file of its own
//! in the work store, which the data API answers `GET /v1/places/{place_id}/nearby` from when asked.
//!
//! It holds the 공항, 철도역, 도시철도역, 초중등학교 and 대학 at their points, how many 상가(상권) stores stand in each H3
//! cell, and the 고속도로 출입시설 of each 시군구 in force; the rules are
//! `foundation_publisher_silver::nearby_facilities`'. Nothing of a parcel is in it but the points of the few parcels
//! the 대학 stand on. A run writes it when a table it is written from moved or a code change asks it whole.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context as _};
use foundation_outbox::object_storage::NEARBY_COPY;
use foundation_publisher_core::code_change;
use foundation_publisher_silver::duckdb::{params, Connection};
use foundation_publisher_silver::duckdb_parquet_stage::{
    table_at, with_contract_columns, DuckDbParquetStage, LakehouseRead,
};
use foundation_publisher_silver::nearby_facilities::{
    field, inside, store_cell, HIGHWAY_FIELDS, HIGHWAY_SOURCE, POINT_FILES, STORE_COORDINATES,
    STORE_SOURCE, UNIVERSITY, UNIVERSITY_SOURCE,
};
use foundation_shared_kernel::settings;
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    gold_versions_support::contract as table_contract,
    search_name_index_sync::{
        beside_the_last, copy_pin, index_contract, serving_store, NearbyCopy, WORK_ENV,
    },
};

/// What the file's record says about it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NearbyAbout {
    /// The rows of each kind the file holds, by the table they are read from.
    pub rows: BTreeMap<String, usize>,
    /// The snapshots it is written from, by table.
    heads: BTreeMap<String, i64>,
}

/// Every table of a source file the facilities are read from.
fn sources<'a>() -> impl Iterator<Item = &'a str> {
    POINT_FILES.iter().map(|file| file.table).chain([
        UNIVERSITY_SOURCE.as_str(),
        STORE_SOURCE.as_str(),
        HIGHWAY_SOURCE.as_str(),
    ])
}

/// Writes the file when it is behind its tables.
///
/// # Errors
/// A setting is missing, the lakehouse or the work store refuses, or the file would hold fewer rows of a kind than the
/// last one allows, or none.
pub async fn run() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let (markers, regions) = (&contract.parcels.markers, &contract.regions);
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let mut heads = BTreeMap::new();
    for table in sources().chain([markers.as_str(), regions.codes.as_str()]) {
        heads.insert(
            table.to_owned(),
            copy_pin(&catalog, table, "facilities").await?,
        );
    }
    let store = serving_store::<NearbyAbout>(&[], NEARBY_COPY).await?;
    let last = store.record().await?;
    if !code_change::whole(code_change::rebuild()?.as_deref())
        && last.as_ref().is_some_and(|last| last.about.heads == heads)
    {
        println!(
            "nearby-facilities {}",
            json!({"heads": heads, "copy": null})
        );
        foundation_publisher_core::pipes::outcome("unchanged", Some(&json!({"heads": heads})));
        return Ok(());
    }
    let work = settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from);
    let path = work.join(&contract.serving_files.nearby);
    let rows = {
        let duck = DuckDbParquetStage::open_reading_lakehouse(&work, &LakehouseRead::from_env()?)?;
        let connection = duck.connection();
        let pinned = |table: &str| -> anyhow::Result<String> {
            let head = heads
                .get(table)
                .with_context(|| format!("{table} is not pinned"))?;
            let at = table_at(table, lakehouse_infrastructure::SnapshotPin::head(*head))?;
            with_contract_columns(connection, table_contract(table)?, &at)
        };
        FacilityFile {
            connection,
            copy: &contract.nearby,
            source: &pinned,
            markers,
            codes: &regions.codes,
            moved: &regions.current_status,
        }
        .write(&path)?
    };
    let counts: Vec<_> = rows
        .iter()
        .map(|(table, count)| {
            let before = last
                .as_ref()
                .and_then(|last| last.about.rows.get(table).copied());
            (table.as_str(), table.as_str(), *count, before)
        })
        .collect();
    let beside = beside_the_last(&counts)?;
    let about = NearbyAbout {
        rows: rows.clone(),
        heads: heads.clone(),
    };
    let key = store.publish(&path, about, last).await?;
    let summary = json!({"heads": heads, "rows": rows, "beside_the_last": beside, "copy": key});
    println!("nearby-facilities {summary}");
    foundation_publisher_core::pipes::outcome("changed", Some(&summary));
    Ok(())
}

/// One writing of the file.
struct FacilityFile<'a> {
    connection: &'a Connection,
    copy: &'a NearbyCopy,
    /// The reference a table is read through.
    source: &'a dyn Fn(&str) -> anyhow::Result<String>,
    markers: &'a str,
    codes: &'a str,
    /// The status of a code that became one code in force.
    moved: &'a str,
}

impl FacilityFile<'_> {
    /// Writes the file at `path`; returns the rows of each source table it holds.
    fn write(&self, path: &Path) -> anyhow::Result<BTreeMap<String, usize>> {
        let _ = std::fs::remove_file(path);
        self.connection.execute_batch(&format!(
            "ATTACH '{file}' AS nearby_copy; \
             CREATE OR REPLACE TEMP TABLE nearby_moves AS \
               SELECT code, current_code FROM {codes} WHERE status = '{moved}' AND current_code <> code; \
             CREATE TABLE nearby_copy.{facilities} \
               (kind VARCHAR, row_key VARCHAR, name VARCHAR, detail VARCHAR, lat DOUBLE, lon DOUBLE); \
             CREATE TABLE nearby_copy.{cells} (cell UBIGINT, stores BIGINT);",
            file = path.to_string_lossy().replace('\'', "''"),
            codes = (self.source)(self.codes)?,
            moved = self.moved,
            facilities = self.copy.facilities,
            cells = self.copy.store_cells,
        ))?;
        let mut rows = BTreeMap::new();
        for file in &POINT_FILES {
            let points = format!(
                "SELECT row_key, provider_fields_json, TRY_CAST(trim({lat}) AS DOUBLE) AS lat, \
                        TRY_CAST(trim({lon}) AS DOUBLE) AS lon FROM ({current})",
                lat = field(file.latitude)?,
                lon = field(file.longitude)?,
                current = self.current(file.table, "row_key, provider_fields_json", "TRUE")?,
            );
            let held = self.insert_facilities(file.key, file.fields, &points)?;
            rows.insert(file.table.to_owned(), held);
        }
        let held =
            self.insert_facilities(UNIVERSITY.0, UNIVERSITY.1, &self.university_points()?)?;
        rows.insert(UNIVERSITY_SOURCE.to_string(), held);
        rows.insert(STORE_SOURCE.to_string(), self.count_stores()?);
        rows.insert(HIGHWAY_SOURCE.to_string(), self.list_highways()?);
        self.connection.execute_batch("DETACH nearby_copy;")?;
        for (table, held) in &rows {
            ensure!(
                *held > 0,
                "{table} gives no located row: the file would say there is none"
            );
        }
        Ok(rows)
    }

    /// `columns` of the current rows of `table` among the keys `filter` keeps, by its contract's rule.
    fn current(&self, table: &str, columns: &str, filter: &str) -> anyhow::Result<String> {
        Ok(table_contract(table)?
            .current_rows_sql_template()
            .with_context(|| format!("{table} keeps no versions per key"))?
            .replace(CURRENT_ROWS_COLUMNS, columns)
            .replace(CURRENT_ROWS_SOURCE, &(self.source)(table)?)
            .replace(CURRENT_ROWS_FILTER, filter))
    }

    /// The rows of `points` that lie in Korea as the facilities of `kind`: their name and, where the file has one,
    /// the word beside it (`fields`).
    fn insert_facilities(
        &self,
        kind: &str,
        fields: &[(&str, &str)],
        points: &str,
    ) -> anyhow::Result<usize> {
        let word = |at: usize| {
            fields
                .get(at)
                .map_or_else(|| Ok("NULL".to_owned()), |(_, header)| field(header))
        };
        Ok(self.connection.execute(
            &format!(
                "INSERT INTO nearby_copy.{} SELECT '{kind}', row_key, {}, {}, lat, lon FROM ({points}) \
                 WHERE {} ORDER BY row_key",
                self.copy.facilities,
                word(0)?,
                word(1)?,
                inside("lat", "lon"),
            ),
            [],
        )?)
    }

    /// The 대학 at the marker point of the parcel their address names: the file gives no point. The markers keep the
    /// numbers of the edition they were drawn from, so both are met by the code in force.
    fn university_points(&self) -> anyhow::Result<String> {
        self.connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE nearby_universities AS \
               SELECT u.row_key, u.provider_fields_json, \
                      coalesce(m.current_code || substr(u.pnu, 11), u.pnu) AS pnu \
               FROM ({universities}) u LEFT JOIN nearby_moves m ON m.code = left(u.pnu, 10) \
               WHERE u.pnu IS NOT NULL; \
             CREATE OR REPLACE TEMP TABLE nearby_university_numbers AS \
               SELECT pnu, pnu AS current_pnu FROM nearby_universities UNION \
               SELECT m.code || substr(u.pnu, 11), u.pnu \
               FROM nearby_universities u JOIN nearby_moves m ON m.current_code = left(u.pnu, 10);",
            universities = self.current(
                UNIVERSITY_SOURCE.as_str(),
                "row_key, provider_fields_json, pnu",
                "TRUE"
            )?,
        ))?;
        let markers = self.current(
            self.markers,
            "pnu, marker_lat, marker_lon",
            "pnu IN (SELECT pnu FROM nearby_university_numbers)",
        )?;
        // The parcel's own marker before one under a number it had.
        Ok(format!(
            "SELECT u.row_key, u.provider_fields_json, p.at.marker_lat AS lat, p.at.marker_lon AS lon \
             FROM nearby_universities u JOIN ( \
               SELECT n.current_pnu, \
                      arg_min({{'marker_lat': k.marker_lat, 'marker_lon': k.marker_lon}}, k.pnu <> n.current_pnu) AS at \
               FROM ({markers}) k JOIN nearby_university_numbers n ON n.pnu = k.pnu GROUP BY 1) p \
             ON p.current_pnu = u.pnu"
        ))
    }

    /// How many of the located stores stand in each H3 cell; returns the stores.
    fn count_stores(&self) -> anyhow::Result<usize> {
        let (latitude, longitude) = STORE_COORDINATES;
        let mut cells: HashMap<u64, i64> = HashMap::new();
        let mut stores = 0;
        let mut statement = self.connection.prepare(&format!(
            "SELECT lat, lon FROM (SELECT TRY_CAST(trim({lat}) AS DOUBLE) AS lat, TRY_CAST(trim({lon}) AS DOUBLE) AS lon \
               FROM ({current})) WHERE {inside}",
            lat = field(latitude)?,
            lon = field(longitude)?,
            current = self.current(STORE_SOURCE.as_str(), "provider_fields_json", "TRUE")?,
            inside = inside("lat", "lon"),
        ))?;
        let mut located = statement.query([])?;
        while let Some(row) = located.next()? {
            *cells
                .entry(store_cell(row.get(0)?, row.get(1)?)?)
                .or_insert(0) += 1;
            stores += 1;
        }
        let mut cells: Vec<_> = cells.into_iter().collect();
        cells.sort_unstable();
        self.connection.execute_batch(
            "CREATE OR REPLACE TEMP TABLE nearby_cells (cell UBIGINT, stores BIGINT);",
        )?;
        let mut appender = self.connection.appender("nearby_cells")?;
        for (cell, held) in cells {
            appender.append_row(params![cell, held])?;
        }
        appender.flush()?;
        self.connection.execute_batch(&format!(
            "INSERT INTO nearby_copy.{} SELECT * FROM nearby_cells ORDER BY cell;",
            self.copy.store_cells
        ))?;
        Ok(stores)
    }

    /// The 고속도로 출입시설 of each 시군구 in force, each said once.
    fn list_highways(&self) -> anyhow::Result<usize> {
        let [(route, route_header), (facility, facility_header)] = HIGHWAY_FIELDS;
        self.connection.execute_batch(&format!(
            "CREATE TABLE nearby_copy.{table} AS \
               SELECT DISTINCT left(coalesce(m.current_code, h.legal_dong_code), 5) AS sigungu, \
                      {route_field} AS {route}, {facility_field} AS {facility} \
               FROM ({current}) h LEFT JOIN nearby_moves m ON m.code = h.legal_dong_code \
               WHERE h.legal_dong_code IS NOT NULL ORDER BY ALL;",
            table = self.copy.highway_access_points,
            route_field = field(route_header)?,
            facility_field = field(facility_header)?,
            current = self.current(
                HIGHWAY_SOURCE.as_str(),
                "legal_dong_code, provider_fields_json",
                "TRUE"
            )?,
        ))?;
        let held: i64 = self.connection.query_row(
            &format!(
                "SELECT count(*) FROM nearby_copy.{}",
                self.copy.highway_access_points
            ),
            [],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(held)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table of a source file: `(row_key, provider_fields_json, code, ingested_at_utc, row_state)` rows, the code its
    /// PNU and its 법정동.
    fn source_file(connection: &Connection, table: &str, rows: &str) -> anyhow::Result<()> {
        connection.execute_batch(&format!(
            "CREATE TABLE {} AS SELECT row_key, provider_fields_json, code AS pnu, left(code, 10) AS legal_dong_code, \
               CAST(ingested AS TIMESTAMP) AS ingested_at_utc, row_state \
             FROM (VALUES {rows}) AS t(row_key, provider_fields_json, code, ingested, row_state);",
            table.replace('.', "_")
        ))?;
        Ok(())
    }

    fn all_sources(connection: &Connection) -> anyhow::Result<()> {
        source_file(
            connection,
            "silver.airport",
            r#"('a', '{"위도(WGS84좌표)": "36.1", "경도(WGS84좌표)": "127.1235", "공항명": "옛 자리"}', NULL, '2099-01-01', NULL),
               ('a', '{"위도(WGS84좌표)": "36.5", "경도(WGS84좌표)": "127.1235", "공항명": "A"}', NULL, '2099-01-02', NULL),
               ('b', '{"위도(WGS84좌표)": "45", "경도(WGS84좌표)": "127.1235", "공항명": "나라 밖"}', NULL, '2099-01-01', NULL),
               ('c', '{"위도(WGS84좌표)": "36.5", "경도(WGS84좌표)": "127.1235", "공항명": "없어짐"}', NULL, '2099-01-01', 'removed')"#,
        )?;
        source_file(
            connection,
            "silver.railway_station",
            r#"('r', '{"위도좌표": "36.2", "경도좌표": " 127.1235 ", "역이름": "R"}', NULL, '2099-01-01', NULL)"#,
        )?;
        source_file(
            connection,
            "silver.subway_station",
            r#"('s', '{"LATITUDE": "36.3", "LONGITUDE": "127.1235", "STATN_NM": "S", "ROUTE_NM": "1호선"}', NULL, '2099-01-01', NULL)"#,
        )?;
        source_file(
            connection,
            "silver.school_location",
            r#"('k', '{"LATITUDE": "36.4", "LONGITUDE": "127.1235", "SCHOOL_NM": "K", "SCHOOL_SE": "초등학교"}', NULL, '2099-01-01', NULL)"#,
        )?;
        source_file(
            connection,
            "silver.university",
            r#"('u1', '{"SCHL_NM": "U1", "SCHL_SE_NM": "대학교"}', '9999920100100010000', '2099-01-01', NULL),
               ('u2', '{"SCHL_NM": "U2"}', '9999910100100020000', '2099-01-01', NULL),
               ('u3', '{"SCHL_NM": "점 없는 필지"}', '9999910100100030000', '2099-01-01', NULL)"#,
        )?;
        source_file(
            connection,
            "silver.commercial_district",
            r#"('1', '{"위도": "36.1235", "경도": "127.1235"}', NULL, '2099-01-01', NULL),
               ('2', '{"위도": "36.1235", "경도": "127.1235"}', NULL, '2099-01-01', NULL),
               ('3', '{"위도": "36.9", "경도": "127.1235"}', NULL, '2099-01-01', NULL),
               ('4', '{"위도": "x", "경도": "127.1235"}', NULL, '2099-01-01', NULL)"#,
        )?;
        source_file(
            connection,
            "silver.highway_access_point",
            r#"('h1', '{"노선명": "가상선", "출입시설": "가IC"}', '9999920100', '2099-01-01', NULL),
               ('h2', '{"노선명": "가상선", "출입시설": "가IC"}', '9999910100', '2099-01-01', NULL),
               ('h3', '{"노선명": "가상선", "출입시설": "나IC"}', '9999910100', '2099-01-01', NULL),
               ('h4', '{"노선명": "가상선", "출입시설": "동 모름"}', NULL, '2099-01-01', NULL)"#,
        )?;
        // 9999920100 became 9999910100; the first 대학's address is under it and its marker under another it had.
        connection.execute_batch(
            "CREATE TABLE moves AS SELECT * FROM (VALUES \
               ('9999920100', '9999910100', 'current'), ('9999930100', '9999910100', 'current'), \
               ('9999910100', '9999910100', 'current'), ('9999940100', NULL, 'split')) AS t(code, current_code, status); \
             CREATE TABLE markers AS SELECT pnu, lat AS marker_lat, lon AS marker_lon, 1 AS version_seq, \
                 NULL::VARCHAR AS row_state FROM (VALUES \
               ('9999930100100010000', 36.6::DOUBLE, 127.1235::DOUBLE), \
               ('9999910100100020000', 36.7, 127.1235), \
               ('9999930100100020000', 36.8, 127.1235)) AS t(pnu, lat, lon);",
        )?;
        Ok(())
    }

    #[test]
    fn the_file_holds_what_may_be_near_by_the_codes_in_force() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        all_sources(&connection)?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("nearby.duckdb");
        let source = |table: &str| -> anyhow::Result<String> {
            Ok(if table == contract.parcels.markers {
                "markers".to_owned()
            } else if table == contract.regions.codes {
                "moves".to_owned()
            } else {
                table.replace('.', "_")
            })
        };
        let file = FacilityFile {
            connection: &connection,
            copy: &contract.nearby,
            source: &source,
            markers: &contract.parcels.markers,
            codes: &contract.regions.codes,
            moved: &contract.regions.current_status,
        };
        let rows = file.write(&path)?;
        assert_eq!(rows.values().sum::<usize>(), 1 + 1 + 1 + 1 + 2 + 3 + 2);
        let copied = Connection::open(&path)?;
        let texts = |sql: String| -> anyhow::Result<Vec<String>> {
            Ok(copied
                .prepare(&sql)?
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?)
        };
        assert_eq!(
            texts(format!(
                "SELECT concat_ws(' ', kind, name, detail, lat) FROM {} ORDER BY lat",
                contract.nearby.facilities
            ))?,
            [
                "railway_station R 36.2",
                "subway_station S 1호선 36.3",
                "school K 초등학교 36.4",
                "airport A 36.5",
                "university U1 대학교 36.6",
                "university U2 36.7",
            ]
        );
        assert_eq!(
            texts(format!(
                "SELECT concat_ws(' ', sigungu, route_name, facility_name) FROM {}",
                contract.nearby.highway_access_points
            ))?,
            ["99999 가상선 가IC", "99999 가상선 나IC"]
        );
        assert_eq!(
            texts(format!(
                "SELECT CAST(stores AS VARCHAR) FROM {} ORDER BY stores",
                contract.nearby.store_cells
            ))?,
            ["1", "2"]
        );
        connection.execute_batch("DELETE FROM silver_airport;")?;
        assert!(file.write(&path).is_err(), "a file without an airport");
        Ok(())
    }
}
