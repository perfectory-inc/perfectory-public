//! The facilities' file (`sync-nearby-facilities`): what may be near a parcel, nationwide, a `DuckDB` file of its own
//! in the work store, which the data API answers `GET /v1/places/{place_id}/nearby` from when asked.
//!
//! It holds the 공항, 철도역, 도시철도역, 초중등학교 and 대학 at their points, how many 상가(상권) stores stand at each
//! point, and the 고속도로 출입시설 of each 시군구 in force; the rules are
//! `foundation_publisher_silver::nearby_facilities`'. Nothing of a parcel is in it but the points of the few parcels
//! the 대학 stand on. A run writes it when a table it is written from moved or a code change asks it whole.
//!
//! The customers' edition is given the same as three tables of its own (`edition_tables`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context as _};
use foundation_outbox::object_storage::NEARBY_COPY;
use foundation_publisher_core::code_change;
use foundation_publisher_silver::duckdb::Connection;
use foundation_publisher_silver::duckdb_parquet_stage::{
    table_at, with_contract_columns, DuckDbParquetStage, LakehouseRead,
};
use foundation_publisher_silver::nearby_facilities::{
    field, inside, HIGHWAY_FIELDS, HIGHWAY_SOURCE, POINT_FILES, STORE_COORDINATES, STORE_SOURCE,
    UNIVERSITY, UNIVERSITY_SOURCE,
};
use foundation_publisher_silver::place_door::{other_codes_sql, other_numbers_sql, NUMBERS_SOURCE};
use foundation_serving_files::datasets::{FACILITY, HIGHWAY_ACCESS, STORE};
use foundation_shared_kernel::settings;
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    edition_tables::{self, Behind, Says, Table, FILE, WHOLE},
    gold_versions_commit::code_version,
    gold_versions_support::contract as table_contract,
    search_index_contract::{
        beside_the_last, copy_pin, index_contract, serving_store, IndexContract, NearbyCopy,
        WORK_ENV,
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

/// What the customers' edition is given of the file: nothing of it is a parcel's, so it is of the edition in service.
fn tables<'a>(contract: &'a IndexContract, edition: &'a str) -> Vec<Table<'a>> {
    let (copy, codes) = (&contract.nearby, contract.regions.codes.as_str());
    let table = |dataset, of, query| Table {
        dataset,
        edition,
        of,
        from: Vec::new(),
        says: Says::Rows(WHOLE, query),
    };
    let located = POINT_FILES.iter().map(|file| file.table).chain([
        UNIVERSITY_SOURCE.as_str(),
        NUMBERS_SOURCE.as_str(),
        &contract.parcels.markers,
        codes,
    ]);
    // The order an answer tells the kinds in.
    let kinds = POINT_FILES
        .iter()
        .map(|file| file.key)
        .chain([UNIVERSITY.0]);
    let kinds: Vec<_> = kinds.map(|kind| format!("'{kind}'")).collect();
    let [(route, _), (facility, _)] = HIGHWAY_FIELDS;
    vec![
        table(
            FACILITY,
            located.collect(),
            format!(
                "SELECT (list_position([{kinds}], kind) - 1)::VARCHAR AS key, kind, row_key, name, detail, lat, lon \
                 FROM {FILE}.{table} ORDER BY key, row_key",
                kinds = kinds.join(", "),
                table = copy.facilities,
            ),
        ),
        table(
            HIGHWAY_ACCESS,
            vec![HIGHWAY_SOURCE.as_str(), codes],
            format!(
                "SELECT sigungu AS key, {route} AS route_name, {facility} AS facility_name \
                 FROM {FILE}.{table} ORDER BY ALL",
                table = copy.highway_access_points,
            ),
        ),
        table(
            STORE,
            vec![STORE_SOURCE.as_str()],
            format!(
                "SELECT printf('%04d', floor(lat * 200)::INTEGER) AS key, lat, lon, stores \
                 FROM {FILE}.{table} ORDER BY key, lon, lat",
                table = copy.stores,
            ),
        ),
    ]
}

/// Writes the file, and gives the edition its tables, where they are behind what they are read from.
///
/// # Errors
/// A setting is missing, the lakehouse or the work store refuses, or the file would hold fewer rows of a kind than the
/// last one allows, or none.
pub async fn run() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let (markers, regions) = (&contract.parcels.markers, &contract.regions);
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let mut heads = BTreeMap::new();
    for table in sources().chain([
        NUMBERS_SOURCE.as_str(),
        markers.as_str(),
        regions.codes.as_str(),
    ]) {
        heads.insert(
            table.to_owned(),
            copy_pin(&catalog, table, "facilities").await?,
        );
    }
    let store = serving_store::<NearbyAbout>(&[], NEARBY_COPY).await?;
    let last = store.record().await?;
    let is_last = !code_change::whole(code_change::rebuild()?.as_deref())
        && last.as_ref().is_some_and(|last| last.about.heads == heads);
    let writer = edition_tables::writer().await?;
    let edition = writer.in_service().await?;
    let behind = tables(&contract, &edition);
    let behind = Behind::of(&writer, behind, &heads, &code_version()?).await?;
    if is_last && behind.is_empty() {
        println!(
            "nearby-facilities {}",
            json!({"heads": heads, "copy": null})
        );
        foundation_publisher_core::pipes::outcome("unchanged", Some(&json!({"heads": heads})));
        return Ok(());
    }
    let work = settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from);
    let path = work.join(&contract.serving_files.nearby);
    let (rows, told) = {
        let duck = DuckDbParquetStage::open_reading_lakehouse(&work, &LakehouseRead::from_env()?)?;
        let connection = duck.connection();
        let pinned = |table: &str| -> anyhow::Result<String> {
            let head = heads
                .get(table)
                .with_context(|| format!("{table} is not pinned"))?;
            let at = table_at(table, lakehouse_infrastructure::SnapshotPin::head(*head))?;
            with_contract_columns(connection, table_contract(table)?, &at)
        };
        let file = FacilityFile {
            connection,
            copy: &contract.nearby,
            source: &pinned,
            markers,
            codes: &regions.codes,
            moved: &regions.current_status,
        };
        let rows = file.write(&path)?;
        (rows, behind.spool_of(connection, &path, &work)?)
    };
    let beside = held_to_the_last(&rows, last.as_ref().map(|last| &last.about))?;
    let about = NearbyAbout {
        rows: rows.clone(),
        heads: heads.clone(),
    };
    let key = match is_last {
        true => None,
        false => Some(store.publish(&path, about, last.as_ref()).await?),
    };
    let told = told.put(&writer).await?;
    let summary = json!({
        "heads": heads, "rows": rows, "beside_the_last": beside, "copy": key, "edition": told,
    });
    println!("nearby-facilities {summary}");
    foundation_publisher_core::pipes::outcome("changed", Some(&summary));
    Ok(())
}

/// The rows of each kind, by the table they are read from, beside the last file's ([`beside_the_last`]).
fn held_to_the_last(
    rows: &BTreeMap<String, usize>,
    last: Option<&NearbyAbout>,
) -> anyhow::Result<Value> {
    let counts: Vec<_> = rows
        .iter()
        .map(|(table, count)| {
            let before = last.and_then(|last| last.rows.get(table).copied());
            (table.as_str(), table.as_str(), *count, before)
        })
        .collect();
    beside_the_last(&counts)
}

/// One writing of the file.
pub struct FacilityFile<'a> {
    pub connection: &'a Connection,
    pub copy: &'a NearbyCopy,
    /// The reference a table is read through.
    pub source: &'a dyn Fn(&str) -> anyhow::Result<String>,
    pub markers: &'a str,
    pub codes: &'a str,
    /// The status of a code that became one code in force.
    pub moved: &'a str,
}

impl FacilityFile<'_> {
    /// Writes the file at `path`; returns the rows of each source table it holds.
    pub fn write(&self, path: &Path) -> anyhow::Result<BTreeMap<String, usize>> {
        let _ = std::fs::remove_file(path);
        self.connection.execute_batch(&format!(
            "ATTACH '{file}' AS nearby_copy; \
             CREATE OR REPLACE TEMP TABLE nearby_moves AS \
               SELECT code, current_code FROM {codes} WHERE status = '{moved}' AND current_code <> code; \
             CREATE TABLE nearby_copy.{facilities} \
               (kind VARCHAR, row_key VARCHAR, name VARCHAR, detail VARCHAR, lat DOUBLE, lon DOUBLE);",
            file = path.to_string_lossy().replace('\'', "''"),
            codes = (self.source)(self.codes)?,
            moved = self.moved,
            facilities = self.copy.facilities,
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

    /// The 대학 at the marker point of the place their address's number belongs to: the file gives no point. A number no
    /// place has held is the one place's that has it under the codes the registry knows the 동 by ([`other_numbers_sql`]).
    fn university_points(&self) -> anyhow::Result<String> {
        let codes = (self.source)(self.codes)?;
        // The numbers they were written under, and every number of a 동 among theirs that changed its code.
        let asked = format!(
            "pnu IN (SELECT pnu FROM nearby_universities) OR left(pnu, 10) IN ( \
               SELECT code FROM {codes} WHERE current_code IN ( \
                 SELECT c.current_code FROM {codes} c JOIN nearby_universities u ON c.code = left(u.pnu, 10)))"
        );
        self.connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE nearby_universities AS {universities}; \
             CREATE OR REPLACE TEMP TABLE nearby_numbers AS {numbers}; \
             CREATE OR REPLACE TEMP TABLE nearby_other_codes AS {other_codes}; \
             CREATE OR REPLACE TEMP TABLE nearby_university_places AS \
               SELECT row_key, provider_fields_json, place_id FROM nearby_universities \
               JOIN (FROM nearby_numbers UNION ALL {other_numbers}) USING (pnu);",
            universities = self.current(
                UNIVERSITY_SOURCE.as_str(),
                "row_key, provider_fields_json, pnu",
                "TRUE"
            )?,
            numbers = self.current(NUMBERS_SOURCE.as_str(), "pnu, place_id, place_unit", &asked)?,
            other_codes = other_codes_sql(&codes, "nearby_numbers"),
            other_numbers = other_numbers_sql("nearby_numbers", "nearby_other_codes"),
        ))?;
        Ok(format!(
            "SELECT row_key, provider_fields_json, marker_lat AS lat, marker_lon AS lon \
             FROM nearby_university_places JOIN ({markers}) USING (place_id)",
            markers = self.current(
                self.markers,
                "place_id, marker_lat, marker_lon",
                "place_id IN (SELECT place_id FROM nearby_university_places)",
            )?,
        ))
    }

    /// How many of the located stores stand at each point (a building's stand at one), from south to north so that a
    /// reader near one parcel skips the rest; returns the stores.
    fn count_stores(&self) -> anyhow::Result<usize> {
        let (latitude, longitude) = STORE_COORDINATES;
        self.connection.execute_batch(&format!(
            "CREATE TABLE nearby_copy.{table} AS \
               SELECT lat, lon, count(*) AS stores FROM ( \
                 SELECT TRY_CAST(trim({lat}) AS DOUBLE) AS lat, TRY_CAST(trim({lon}) AS DOUBLE) AS lon FROM ({current})) \
               WHERE {inside} GROUP BY ALL ORDER BY lat, lon;",
            table = self.copy.stores,
            lat = field(latitude)?,
            lon = field(longitude)?,
            current = self.current(STORE_SOURCE.as_str(), "provider_fields_json", "TRUE")?,
            inside = inside("lat", "lon"),
        ))?;
        let held: i64 = self.connection.query_row(
            &format!(
                "SELECT CAST(coalesce(sum(stores), 0) AS BIGINT) FROM nearby_copy.{}",
                self.copy.stores
            ),
            [],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(held)?)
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
    use crate::edition_tables::tests::given;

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
               ('u3', '{"SCHL_NM": "점 없는 필지"}', '9999910100100030000', '2099-01-01', NULL),
               ('u4', '{"SCHL_NM": "U4"}', '9999920100100050000', '2099-01-01', NULL),
               ('u5', '{"SCHL_NM": "없는 번호"}', '9999920100100060000', '2099-01-01', NULL),
               ('u6', '{"SCHL_NM": "U6"}', '9999930100100010000', '2099-01-01', NULL),
               ('u7', '{"SCHL_NM": "두 땅의 번호"}', '9999930100100020000', '2099-01-01', NULL)"#,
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
        // 9999930100 became 9999920100, and that 9999910100. The first 대학's address is under the number its place had
        // there, the fourth's and the sixth's under ones the registry never saw their place have, and the last's under
        // one that is another lot's under each code.
        connection.execute_batch(
            "CREATE TABLE moves AS SELECT * FROM (VALUES \
               ('9999930100', '9999910100', 'current', 2), ('9999920100', '9999910100', 'current', 1), \
               ('9999910100', '9999910100', 'current', 0), ('9999940100', NULL, 'split', 0)) AS t(code, current_code, status, hops); \
             CREATE TABLE gold_place_number AS SELECT *, '9999910100' AS place_unit, 1 AS version_seq, \
                 NULL::VARCHAR AS row_state \
             FROM (VALUES \
               ('9999920100100010000', 'p1'), ('9999910100100010000', 'p1'), ('9999910100100020000', 'p2'), \
               ('9999920100100020000', 'p1'), ('9999910100100030000', 'p3'), ('9999910100100050000', 'p5')) AS t(pnu, place_id); \
             CREATE TABLE markers AS SELECT place_id, lat AS marker_lat, 127.1235 AS marker_lon, 1 AS version_seq, \
                 NULL::VARCHAR AS row_state \
             FROM (VALUES ('p1', 36.6), ('p2', 36.7), ('p4', 36.8), ('p5', 36.75)) AS t(place_id, lat);",
        )?;
        Ok(())
    }

    /// The file of the tables [`all_sources`] left, at `path`.
    fn write(
        connection: &Connection,
        contract: &IndexContract,
        path: &Path,
    ) -> anyhow::Result<BTreeMap<String, usize>> {
        let source = |table: &str| -> anyhow::Result<String> {
            Ok(if table == contract.parcels.markers {
                "markers".to_owned()
            } else if table == contract.regions.codes {
                "moves".to_owned()
            } else {
                table.replace('.', "_")
            })
        };
        FacilityFile {
            connection,
            copy: &contract.nearby,
            source: &source,
            markers: &contract.parcels.markers,
            codes: &contract.regions.codes,
            moved: &contract.regions.current_status,
        }
        .write(path)
    }

    /// A 대학 stands at its place's marker: one that names no place, as before its table is built again, is no point.
    #[test]
    fn without_the_universities_the_last_file_had_the_last_file_stays() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        all_sources(&connection)?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("nearby.duckdb");
        let last = NearbyAbout {
            rows: write(&connection, &contract, &path)?,
            heads: BTreeMap::new(),
        };
        assert!(held_to_the_last(&last.rows, Some(&last)).is_ok());
        connection.execute_batch("UPDATE markers SET place_id = NULL WHERE place_id <> 'p1';")?;
        let refused = held_to_the_last(&write(&connection, &contract, &path)?, Some(&last))
            .expect_err("two of four")
            .to_string();
        assert!(refused.contains("2 silver.university"), "{refused}");
        connection.execute_batch("UPDATE markers SET place_id = NULL;")?;
        assert!(
            write(&connection, &contract, &path).is_err(),
            "a file without a 대학"
        );
        Ok(())
    }

    #[test]
    fn the_file_holds_what_may_be_near_by_the_codes_in_force() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        all_sources(&connection)?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("nearby.duckdb");
        let rows = write(&connection, &contract, &path)?;
        assert_eq!(rows.values().sum::<usize>(), 1 + 1 + 1 + 1 + 4 + 3 + 2);
        let copied = Connection::open(&path)?;
        let texts = |sql: String| -> anyhow::Result<Vec<String>> {
            Ok(copied
                .prepare(&sql)?
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?)
        };
        assert_eq!(
            texts(format!(
                "SELECT concat_ws(' ', kind, name, detail, lat) FROM {} ORDER BY lat, name",
                contract.nearby.facilities
            ))?,
            [
                "railway_station R 36.2",
                "subway_station S 1호선 36.3",
                "school K 초등학교 36.4",
                "airport A 36.5",
                "university U1 대학교 36.6",
                "university U6 36.6",
                "university U2 36.7",
                "university U4 36.75",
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
                "SELECT concat_ws(' ', lat, stores) FROM {}",
                contract.nearby.stores
            ))?,
            ["36.1235 2", "36.9 1"]
        );
        connection.execute_batch("DELETE FROM silver_airport;")?;
        assert!(
            write(&connection, &contract, &path).is_err(),
            "a file without an airport"
        );
        Ok(())
    }

    /// By the columns the data API reads, in the order its answers tell them.
    #[tokio::test]
    async fn the_edition_is_given_what_the_file_holds() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        all_sources(&connection)?;
        // One more point of the band of latitude the first stores stand in, north of them and to the west.
        connection.execute_batch(
            r#"INSERT INTO silver_commercial_district BY NAME SELECT 'w' AS row_key,
                 '{"위도": "36.1245", "경도": "127.1230"}' AS provider_fields_json, TIMESTAMP '2099-01-01' AS ingested_at_utc;"#,
        )?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("nearby.duckdb");
        write(&connection, &contract, &path)?;
        let edition = given(&connection, tables(&contract, ""), Some(&path)).await?;
        let of_a_point = ["key", "kind", "row_key", "name", "detail", "lat", "lon"];
        assert_eq!(
            edition.rows(FACILITY, &of_a_point).await?,
            [
                "0 airport a A - 36.5 127.1235",
                "1 railway_station r R - 36.2 127.1235",
                "2 subway_station s S 1호선 36.3 127.1235",
                "3 school k K 초등학교 36.4 127.1235",
                "4 university u1 U1 대학교 36.6 127.1235",
                "4 university u2 U2 - 36.7 127.1235",
                "4 university u4 U4 - 36.75 127.1235",
                "4 university u6 U6 - 36.6 127.1235",
            ]
        );
        assert_eq!(
            edition
                .rows(HIGHWAY_ACCESS, &["key", "route_name", "facility_name"])
                .await?,
            ["99999 가상선 가IC", "99999 가상선 나IC"]
        );
        assert_eq!(
            edition
                .rows(STORE, &["key", "lat", "lon", "stores"])
                .await?,
            [
                "7224 36.1245 127.123 1",
                "7224 36.1235 127.1235 2",
                "7380 36.9 127.1235 1",
            ]
        );
        Ok(())
    }
}
