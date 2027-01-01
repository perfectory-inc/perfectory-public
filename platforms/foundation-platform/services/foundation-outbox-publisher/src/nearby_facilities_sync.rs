//! The facilities (`sync-nearby-facilities`): what may be near a parcel, nationwide, as three tables of the customers'
//! edition (`edition_tables`), which the data API answers `GET /v1/places/{place_id}/nearby` from when asked.
//!
//! They hold the 공항, 철도역, 도시철도역, 초중등학교 and 대학 at their points, how many 상가(상권) stores stand at each
//! point, and the 고속도로 출입시설 of each 시군구 in force; the rules are
//! `foundation_publisher_silver::nearby_facilities`'. Nothing of a parcel is in them but the points of the few parcels
//! the 대학 stand on. A run gives one when a table it is read from moved or other code reads it.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{ensure, Context as _};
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
use serde_json::json;

use crate::{
    edition_tables::{self, Behind, Count, Says, Table, WHOLE},
    gold_versions_commit::code_version,
    gold_versions_support::contract as table_contract,
    search_index_contract::{copy_pin, index_contract, IndexContract, WORK_ENV},
};

/// Each kind of facility with a point and the source file's table it is read from, in the order an answer tells them in.
fn kinds<'a>() -> impl Iterator<Item = (&'a str, &'a str)> {
    let files = POINT_FILES.iter().map(|file| (file.key, file.table));
    files.chain([(UNIVERSITY.0, UNIVERSITY_SOURCE.as_str())])
}

/// What the customers' edition is given: nothing of it is a parcel's, so it is of the edition in service.
fn tables<'a>(contract: &'a IndexContract, edition: &'a str) -> Vec<Table<'a>> {
    let codes = contract.regions.codes.as_str();
    let table = |dataset, of, counts, query| Table {
        dataset,
        edition,
        of,
        from: Vec::new(),
        counts,
        says: Says::Rows(WHOLE, query),
    };
    // What there is of a source file, by its table.
    let count = |of: &'a str, query| Count {
        what: of.to_owned(),
        of,
        query,
    };
    let located = kinds().map(|(_, file)| file).chain([
        NUMBERS_SOURCE.as_str(),
        &contract.parcels.markers,
        codes,
    ]);
    let counts = kinds().map(|(kind, file)| {
        let rows = format!("SELECT count(*) FROM nearby_facilities WHERE kind = '{kind}'");
        count(file, rows)
    });
    let kinds: Vec<_> = kinds().map(|(kind, _)| format!("'{kind}'")).collect();
    let [(route, _), (facility, _)] = HIGHWAY_FIELDS;
    vec![
        table(
            FACILITY,
            located.collect(),
            counts.collect(),
            format!(
                "SELECT (list_position([{kinds}], kind) - 1)::VARCHAR AS key, kind, row_key, name, detail, lat, lon \
                 FROM nearby_facilities ORDER BY key, row_key",
                kinds = kinds.join(", "),
            ),
        ),
        table(
            HIGHWAY_ACCESS,
            vec![HIGHWAY_SOURCE.as_str(), codes],
            vec![count(
                HIGHWAY_SOURCE.as_str(),
                "SELECT count(*) FROM nearby_highway_access_points".to_owned(),
            )],
            format!(
                "SELECT sigungu AS key, {route} AS route_name, {facility} AS facility_name \
                 FROM nearby_highway_access_points ORDER BY ALL"
            ),
        ),
        table(
            STORE,
            vec![STORE_SOURCE.as_str()],
            vec![count(
                STORE_SOURCE.as_str(),
                "SELECT coalesce(sum(stores), 0) FROM nearby_stores".to_owned(),
            )],
            "SELECT printf('%04d', floor(lat * 200)::INTEGER) AS key, lat, lon, stores \
             FROM nearby_stores ORDER BY key, lon, lat"
                .to_owned(),
        ),
    ]
}

/// Gives the edition its tables where they are behind what they are read from.
///
/// # Errors
/// A setting is missing, the lakehouse or the work store refuses, or there would be fewer rows of a kind than the gate
/// allows beside the edition's, or none.
pub async fn run() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let (markers, regions) = (&contract.parcels.markers, &contract.regions);
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let mut heads = BTreeMap::new();
    for table in kinds().map(|(_, file)| file).chain([
        STORE_SOURCE.as_str(),
        HIGHWAY_SOURCE.as_str(),
        NUMBERS_SOURCE.as_str(),
        markers.as_str(),
        regions.codes.as_str(),
    ]) {
        heads.insert(
            table.to_owned(),
            copy_pin(&catalog, table, "facilities").await?,
        );
    }
    let writer = edition_tables::writer().await?;
    let edition = writer.in_service().await?;
    let behind = tables(&contract, &edition);
    let behind = Behind::of(&writer, behind, &heads, &code_version()?).await?;
    if behind.is_empty() {
        println!("nearby-facilities {}", json!({"heads": heads}));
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
        let facilities = Facilities {
            connection,
            source: &pinned,
            markers,
            codes: &regions.codes,
            moved: &regions.current_status,
        };
        facilities.leave()?;
        behind.spool(connection, &work)?
    };
    let told = told.put(&writer).await?;
    let summary = json!({"heads": heads, "edition": told});
    println!("nearby-facilities {summary}");
    foundation_publisher_core::pipes::outcome("changed", Some(&summary));
    Ok(())
}

/// What a run reads to leave the facilities.
struct Facilities<'a> {
    connection: &'a Connection,
    /// The reference a table is read through.
    source: &'a dyn Fn(&str) -> anyhow::Result<String>,
    markers: &'a str,
    codes: &'a str,
    /// The status of a code that became one code in force.
    moved: &'a str,
}

impl Facilities<'_> {
    /// Leaves the tables that the queries of [`tables`] read.
    fn leave(&self) -> anyhow::Result<()> {
        self.connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE nearby_moves AS \
               SELECT code, current_code FROM {codes} WHERE status = '{moved}' AND current_code <> code; \
             CREATE OR REPLACE TEMP TABLE nearby_facilities \
               (kind VARCHAR, row_key VARCHAR, name VARCHAR, detail VARCHAR, lat DOUBLE, lon DOUBLE);",
            codes = (self.source)(self.codes)?,
            moved = self.moved,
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
            rows.insert(file.table, held);
        }
        let held =
            self.insert_facilities(UNIVERSITY.0, UNIVERSITY.1, &self.university_points()?)?;
        rows.insert(UNIVERSITY_SOURCE.as_str(), held);
        for (table, held) in &rows {
            ensure!(
                *held > 0,
                "{table} gives no located row: an answer would say there is none"
            );
        }
        self.count_stores()?;
        self.list_highways()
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
                "INSERT INTO nearby_facilities SELECT '{kind}', row_key, {}, {}, lat, lon FROM ({points}) \
                 WHERE {} ORDER BY row_key",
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
    /// reader near one parcel skips the rest.
    fn count_stores(&self) -> anyhow::Result<()> {
        let (latitude, longitude) = STORE_COORDINATES;
        Ok(self.connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE nearby_stores AS \
               SELECT lat, lon, count(*) AS stores FROM ( \
                 SELECT TRY_CAST(trim({lat}) AS DOUBLE) AS lat, TRY_CAST(trim({lon}) AS DOUBLE) AS lon FROM ({current})) \
               WHERE {inside} GROUP BY ALL ORDER BY lat, lon;",
            lat = field(latitude)?,
            lon = field(longitude)?,
            current = self.current(STORE_SOURCE.as_str(), "provider_fields_json", "TRUE")?,
            inside = inside("lat", "lon"),
        ))?)
    }

    /// The 고속도로 출입시설 of each 시군구 in force, each said once.
    fn list_highways(&self) -> anyhow::Result<()> {
        let [(route, route_header), (facility, facility_header)] = HIGHWAY_FIELDS;
        Ok(self.connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE nearby_highway_access_points AS \
               SELECT DISTINCT left(coalesce(m.current_code, h.legal_dong_code), 5) AS sigungu, \
                      {route_field} AS {route}, {facility_field} AS {facility} \
               FROM ({current}) h LEFT JOIN nearby_moves m ON m.code = h.legal_dong_code \
               WHERE h.legal_dong_code IS NOT NULL ORDER BY ALL;",
            route_field = field(route_header)?,
            facility_field = field(facility_header)?,
            current = self.current(
                HIGHWAY_SOURCE.as_str(),
                "legal_dong_code, provider_fields_json",
                "TRUE"
            )?,
        ))?)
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

    /// The facilities of the tables [`all_sources`] left.
    fn leave(connection: &Connection, contract: &IndexContract) -> anyhow::Result<()> {
        let source = |table: &str| -> anyhow::Result<String> {
            Ok(if table == contract.parcels.markers {
                "markers".to_owned()
            } else if table == contract.regions.codes {
                "moves".to_owned()
            } else {
                table.replace('.', "_")
            })
        };
        Facilities {
            connection,
            source: &source,
            markers: &contract.parcels.markers,
            codes: &contract.regions.codes,
            moved: &contract.regions.current_status,
        }
        .leave()
    }

    /// A 대학 stands at its place's marker: one that names no place, as before its table is built again, is no point.
    #[tokio::test]
    async fn without_the_universities_the_last_ones_had_the_last_ones_stay() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        all_sources(&connection)?;
        leave(&connection, &contract)?;
        let edition = given(&connection, tables(&contract, "")).await?;
        edition.give(&connection, tables(&contract, ""), 2).await?;
        connection.execute_batch("UPDATE markers SET place_id = NULL WHERE place_id <> 'p1';")?;
        leave(&connection, &contract)?;
        let refused = edition.give(&connection, tables(&contract, ""), 3).await;
        let refused = format!("{:#}", refused.expect_err("two of four"));
        assert!(refused.contains("2 silver.university"), "{refused}");
        connection.execute_batch("UPDATE markers SET place_id = NULL;")?;
        assert!(
            leave(&connection, &contract).is_err(),
            "facilities without a 대학"
        );
        Ok(())
    }

    #[test]
    fn a_source_of_no_located_row_is_refused() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        all_sources(&connection)?;
        connection.execute_batch("DELETE FROM silver_airport;")?;
        let refused = leave(&connection, &index_contract()?).expect_err("no airport");
        assert!(refused.to_string().contains("silver.airport"), "{refused}");
        Ok(())
    }

    /// By the columns the data API reads, in the order its answers tell them.
    #[tokio::test]
    async fn the_edition_is_given_what_may_be_near_by_the_codes_in_force() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        all_sources(&connection)?;
        // One more point of the band of latitude the first stores stand in, north of them and to the west.
        connection.execute_batch(
            r#"INSERT INTO silver_commercial_district BY NAME SELECT 'w' AS row_key,
                 '{"위도": "36.1245", "경도": "127.1230"}' AS provider_fields_json, TIMESTAMP '2099-01-01' AS ingested_at_utc;"#,
        )?;
        leave(&connection, &contract)?;
        let edition = given(&connection, tables(&contract, "")).await?;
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
