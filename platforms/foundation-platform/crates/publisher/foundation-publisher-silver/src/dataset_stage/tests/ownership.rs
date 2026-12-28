//! The ownership kind's rules on synthetic inputs (PNUs under `99999`): the newest release's rows
//! with their ties, owners sorted on their fields with a null first, the page bound, unit owners
//! counted per 소유구분명, a former number on its place, a PNU no place holds and a removed row left
//! out, the bytes Spark writes, and the partial diff.

use duckdb::Connection;
use sha2::{Digest, Sha256};

use crate::{
    dataset_stage::DatasetStage, kind_versions_stage::KindVersionsStage, place_door::test_places,
};

const EDITION: &str = "synthetic__parcel-209906";
const FACTORY: &str = "9999910100100010000";
const COMPLEX: &str = "9999910100100020000";
const MANY: &str = "9999910100100030000";
const REMOVED: &str = "9999910100100040000";
const UNSERVED: &str = "9999910100100050000";
const MOVED: &str = "9999910300100010000";
const OLD_CODE: &str = "9999910200100010000";

/// The stage of the folder these rules are the documents of.
fn folder() -> anyhow::Result<&'static DatasetStage> {
    crate::dataset_folders::stage("by-pnu/ownership")
}

/// The owners a document lists.
const OWNER_PAGE_BOUND: u32 = 100;

/// One owner row: (pnu, 집합건물일련번호, 공유인일련번호, 소유구분코드, 소유구분명, 변동일자, 공유인수,
/// release, ingested, `row_state`, how many times the source holds it).
struct Row {
    pnu: &'static str,
    serial: Option<&'static str>,
    co_owner: String,
    kind_code: Option<&'static str>,
    kind_name: Option<&'static str>,
    changed_on: &'static str,
    count: i32,
    release: &'static str,
    ingested: &'static str,
    state: Option<&'static str>,
    times: Option<i32>,
}

fn text(value: Option<&str>) -> String {
    value.map_or_else(|| "NULL".to_owned(), |value| format!("'{value}'"))
}

impl Row {
    fn values(&self) -> String {
        format!(
            "('{pnu}', {serial}, '202610', {code}, {name}, NULL, NULL, '03', '매매', \
             '{changed}', {count}, '20261001', '{co_owner}', 'r-{co_owner}', '{release}', \
             TIMESTAMP '{ingested}', {state}, {times})",
            pnu = self.pnu,
            serial = text(self.serial),
            code = text(self.kind_code),
            name = text(self.kind_name),
            changed = self.changed_on,
            count = self.count,
            co_owner = self.co_owner,
            release = self.release,
            ingested = self.ingested,
            state = text(self.state),
            times = self
                .times
                .map_or_else(|| "NULL".to_owned(), |times| times.to_string()),
        )
    }
}

fn row(pnu: &'static str, serial: Option<&'static str>, co_owner: &str) -> Row {
    Row {
        pnu,
        serial,
        co_owner: co_owner.to_owned(),
        kind_code: Some("01"),
        kind_name: Some("개인"),
        changed_on: "20200101",
        count: 1,
        release: "release-209902",
        ingested: "2099-02-01",
        state: None,
        times: None,
    }
}

fn load(connection: &Connection, rows: &[Row]) -> anyhow::Result<()> {
    connection.execute_batch(&test_places(&[
        ("P-FACTORY", "9999910100", &[FACTORY]),
        ("P-COMPLEX", "9999910100", &[COMPLEX]),
        ("P-MANY", "9999910100", &[MANY]),
        ("P-REMOVED", "9999910100", &[REMOVED]),
        ("P-MOVED", "9999910200", &[MOVED, OLD_CODE]),
    ]))?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE silver_land_ownership (pnu VARCHAR, collective_building_serial_no VARCHAR, \
           base_year_month VARCHAR, ownership_kind_code VARCHAR, ownership_kind_name VARCHAR, \
           state_agency_kind_code VARCHAR, \
           state_agency_kind_name VARCHAR, ownership_change_reason_code VARCHAR, \
           ownership_change_reason VARCHAR, ownership_changed_on VARCHAR, co_owner_count INTEGER, \
           data_reference_date VARCHAR, co_owner_serial_no VARCHAR, source_record_id VARCHAR, \
           source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP, row_state VARCHAR, \
           source_row_count INTEGER); \
         INSERT INTO silver_land_ownership VALUES {};",
        rows.iter().map(Row::values).collect::<Vec<_>>().join(", ")
    ))?;
    Ok(())
}

fn rows() -> Vec<Row> {
    let mut rows = vec![
        // An older release of the factory: only the newest release counts.
        Row {
            release: "release-209901",
            ingested: "2099-01-01",
            ..row(FACTORY, Some("0000"), "000009")
        },
        Row {
            changed_on: "20200101",
            count: 2,
            ..row(FACTORY, Some("0000"), "000002")
        },
        Row {
            changed_on: "20190101",
            count: 2,
            ..row(FACTORY, None, "000001")
        },
        // The same 공유인 without a 소유구분코드: a null sorts first.
        Row {
            kind_code: None,
            changed_on: "20210101",
            ..row(FACTORY, Some(""), "000001")
        },
        // Unit owners of a collective building: counted per 소유구분명, most first, a null name first
        // among equals.
        Row {
            kind_name: Some("법인"),
            ..row(COMPLEX, Some("0001"), "000001")
        },
        row(COMPLEX, Some("0002"), "000001"),
        row(COMPLEX, Some("0003"), "000001"),
        Row {
            kind_name: None,
            ..row(COMPLEX, Some("0004"), "000001")
        },
        // Removed in the newest release: no document.
        Row {
            release: "release-209901",
            ingested: "2099-01-01",
            ..row(REMOVED, None, "000001")
        },
        Row {
            state: Some("removed"),
            ..row(REMOVED, None, "000001")
        },
        // Under the number the moved place had before a reorganization.
        row(OLD_CODE, None, "000001"),
        // A PNU no standing place holds.
        row(UNSERVED, None, "000001"),
    ];
    for serial in 1..=OWNER_PAGE_BOUND + 5 {
        rows.push(row(MANY, None, &format!("{serial:06}")));
    }
    rows
}

fn built(connection: &Connection) -> anyhow::Result<Vec<(String, String, i64, String)>> {
    Ok(connection
        .prepare("SELECT pnu, ownership_json, owner_total, row_digest FROM built ORDER BY pnu")?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<Vec<_>, _>>()?)
}

/// An owner as Spark's `to_json` writes it (every field, a null as `null`).
fn owner(co_owner: &str, kind_code: Option<&str>, changed_on: &str, count: i32) -> String {
    let code = kind_code.map_or_else(|| "null".to_owned(), |code| format!("\"{code}\""));
    format!(
        "{{\"co_owner_serial_no\":\"{co_owner}\",\"ownership_kind_code\":{code},\
         \"ownership_kind_name\":\"개인\",\
         \"state_agency_kind_code\":null,\"state_agency_kind_name\":null,\
         \"ownership_change_reason_code\":\"03\",\"ownership_change_reason\":\"매매\",\
         \"ownership_changed_on\":\"{changed_on}\",\"co_owner_count\":{count}}}"
    )
}

fn document(owners: &[String], unit_total: i64, kinds: &str, latest: &str) -> String {
    format!(
        "{{\"owners\":[{}],\"unit_owner_total\":{unit_total},\"unit_owner_kinds\":[{kinds}],\
         \"latest_changed_on\":\"{latest}\",\"base_year_month\":\"202610\",\
         \"data_reference_date\":\"20261001\"}}",
        owners.join(",")
    )
}

fn digest(place: &str, pnu: &str, document: &str, total: i64) -> anyhow::Result<String> {
    // The digest is of the content columns, the null attached_via left out.
    let content = format!(
        "{{\"ownership_json\":{},\"owner_total\":{total},\"place_id\":\"{place}\",\"pnu\":\"{pnu}\",\
         \"place_unit\":\"9999910100\"}}",
        serde_json::to_string(document)?
    );
    Ok(format!("{:x}", Sha256::digest(content.as_bytes())))
}

fn build_all(connection: &Connection) -> anyhow::Result<Vec<(String, String, i64, String)>> {
    folder()?.build(
        connection,
        true,
        "999990000000000001",
        "2099-03-01T00:00:00Z",
    )?;
    crate::kind_versions_stage::ensure_no_commit_tables(connection)?;
    built(connection)
}

#[test]
fn a_document_is_spark_s_bytes_with_owners_sorted_null_first() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, &rows())?;
    let read = crate::kind_versions_stage::read_for_test(folder()?, &connection, EDITION, "")?;
    // The factory's three newest rows, four unit rows, the bounded parcel's 105 and the moved one.
    assert_eq!(
        (read.served_parcels, read.rows),
        (5, 3 + 4 + u64::from(OWNER_PAGE_BOUND) + 5 + 1)
    );
    let rows = build_all(&connection)?;
    let pnus: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    // The parcel of the removed row has none, nor a number of no place; the former number's row is its place's.
    assert_eq!(pnus, [FACTORY, COMPLEX, MANY, MOVED]);

    let (_, factory, total, row_digest) = &rows[0];
    let expected = document(
        &[
            owner("000001", None, "20210101", 1),
            owner("000001", Some("01"), "20190101", 2),
            owner("000002", Some("01"), "20200101", 2),
        ],
        0,
        "",
        "20210101",
    );
    assert_eq!(factory, &expected);
    assert_eq!(*total, 3);
    assert_eq!(row_digest, &digest("P-FACTORY", FACTORY, &expected, 3)?);
    Ok(())
}

/// A 시도 whose lots no owner row is written to is built beside the others: over an empty table of text the rule that
/// counts a repeated row is refused, and the whole build with it.
#[test]
fn a_sido_with_no_row_of_an_input_is_built() -> anyhow::Result<()> {
    use crate::input_source::Source;
    use crate::kind_versions_stage::{load_region, spool};
    let connection = Connection::open_in_memory()?;
    load(&connection, &[row(FACTORY, None, "000001")])?;
    let bare = FACTORY.replacen("99", "98", 1);
    connection.execute_batch(&format!(
        "INSERT INTO gold_place_id_registry VALUES ('parcel', '98', 'P-BARE', 'current', '{bare}', 1); \
         INSERT INTO gold_place_number VALUES ('{bare}', 'P-BARE', '{}', 1);",
        &bare[..10]
    ))?;
    let dir = tempfile::tempdir()?;
    let spooled = spool(
        folder()?,
        &connection,
        &Source::Local,
        EDITION,
        "",
        dir.path(),
    )?;
    assert_eq!(spooled.sidos.iter().collect::<Vec<_>>(), ["98", "99"]);
    for (sido, documents) in [("98", 0), ("99", 1)] {
        load_region(folder()?, &connection, dir.path(), "", sido)?;
        assert_eq!(build_all(&connection)?.len(), documents);
    }
    Ok(())
}

/// While a source keeps a lot under both its numbers, the owners are those under the one it shows.
#[test]
fn a_place_written_under_two_numbers_has_the_owners_of_the_one_it_shows() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(
        &connection,
        &[row(OLD_CODE, None, "000001"), row(MOVED, None, "000002")],
    )?;
    crate::kind_versions_stage::read_for_test(folder()?, &connection, EDITION, "")?;
    // The row left for the newer one is on its place still: the door stopped none.
    assert_eq!(
        crate::kind_versions_stage::account_for_test(folder()?, &connection)?["rows"],
        serde_json::json!({"owners": {"written": 2, "unplaced": 0}})
    );
    let rows = build_all(&connection)?;
    let documents: Vec<_> = rows
        .iter()
        .map(|row| (row.0.as_str(), row.1.as_str()))
        .collect();
    let owners = [owner("000002", Some("01"), "20200101", 1)];
    assert_eq!(
        documents,
        [(MOVED, document(&owners, 0, "", "20200101").as_str())]
    );
    Ok(())
}

#[test]
fn unit_owners_are_counted_most_first_and_a_null_name_first_among_equals() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, &rows())?;
    crate::kind_versions_stage::read_for_test(folder()?, &connection, EDITION, "")?;
    let rows = build_all(&connection)?;
    let (_, complex, total, _) = &rows[1];
    let expected = document(
        &[],
        4,
        "{\"ownership_kind_name\":\"개인\",\"count\":2},\
         {\"ownership_kind_name\":null,\"count\":1},\
         {\"ownership_kind_name\":\"법인\",\"count\":1}",
        "20200101",
    );
    assert_eq!(complex, &expected);
    assert_eq!(*total, 0);
    Ok(())
}

/// Silver folds equal rows into one and says how many they were: each of them is an owner still.
#[test]
fn a_row_the_source_holds_twice_is_two_owners_in_the_list_and_in_every_count() -> anyhow::Result<()>
{
    let connection = Connection::open_in_memory()?;
    load(
        &connection,
        &[
            Row {
                times: Some(2),
                ..row(FACTORY, None, "000001")
            },
            row(FACTORY, None, "000002"),
            Row {
                times: Some(3),
                ..row(FACTORY, Some("0001"), "000001")
            },
        ],
    )?;
    crate::kind_versions_stage::read_for_test(folder()?, &connection, EDITION, "")?;
    let rows = build_all(&connection)?;
    let twice = owner("000001", Some("01"), "20200101", 1);
    assert_eq!(
        rows[0].1,
        document(
            &[
                twice.clone(),
                twice,
                owner("000002", Some("01"), "20200101", 1)
            ],
            3,
            "{\"ownership_kind_name\":\"개인\",\"count\":3}",
            "20200101",
        )
    );
    assert_eq!(rows[0].2, 3);
    Ok(())
}

#[test]
fn a_parcel_past_the_bound_keeps_the_first_owners_and_counts_all() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, &rows())?;
    crate::kind_versions_stage::read_for_test(folder()?, &connection, EDITION, "")?;
    let rows = build_all(&connection)?;
    let (_, many, total, _) = &rows[2];
    let owners: Vec<String> = (1..=OWNER_PAGE_BOUND)
        .map(|serial| owner(&format!("{serial:06}"), Some("01"), "20200101", 1))
        .collect();
    assert_eq!(many, &document(&owners, 0, "", "20200101"));
    assert_eq!(*total, i64::from(OWNER_PAGE_BOUND) + 5);
    Ok(())
}

#[test]
fn a_partial_run_names_only_the_parcels_whose_rows_or_service_changed() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, &rows())?;
    crate::kind_versions_stage::read_for_test(folder()?, &connection, EDITION, "_old")?;
    // A new release changes one factory owner's 변동일자; nothing else moves.
    let mut newer = rows();
    newer.push(Row {
        release: "release-209903",
        ingested: "2099-03-01",
        changed_on: "20990101",
        ..row(FACTORY, None, "000001")
    });
    load(&connection, &newer)?;
    crate::kind_versions_stage::read_for_test(folder()?, &connection, EDITION, "")?;
    assert_eq!(
        crate::kind_versions_stage::changed_for_test(folder()?, &connection)?,
        1
    );
    folder()?.build(
        &connection,
        false,
        "999990000000000002",
        "2099-03-02T00:00:00Z",
    )?;
    let rows = built(&connection)?;
    assert_eq!(rows.len(), 1);
    let (pnu, factory, total, _) = &rows[0];
    assert_eq!(pnu, FACTORY);
    // The new release holds the parcel: its one row is now every owner.
    assert_eq!(
        factory,
        &document(
            &[owner("000001", Some("01"), "20990101", 1)],
            0,
            "",
            "20990101"
        )
    );
    assert_eq!(*total, 1);
    Ok(())
}

#[test]
fn the_parts_of_a_sido_build_the_documents_one_statement_would() -> anyhow::Result<()> {
    use crate::kind_versions_parts::{build_cut, Cut};
    let connection = Connection::open_in_memory()?;
    load(&connection, &rows())?;
    crate::kind_versions_stage::read_for_test(folder()?, &connection, EDITION, "")?;
    let whole = build_all(&connection)?;
    assert_eq!(whole.len(), 4);
    let views = || -> anyhow::Result<i64> {
        Ok(connection.query_row(
            "SELECT count(*) FROM duckdb_views() WHERE NOT internal",
            [],
            |row| row.get(0),
        )?)
    };
    let of_the_read = views()?;
    let stamps = ("999990000000000001", "2099-03-01T00:00:00Z");
    // One part (every synthetic place was born under 99999), and its two 동 of birth once it holds more rows than a
    // part may, or is cut by them.
    for (digits, rows, parts) in [(5, u64::MAX, 1), (5, 1, 2), (10, 1, 2)] {
        folder()?.create_built(&connection)?;
        let cut = Cut { digits, rows };
        let built_parts = build_cut(folder()?, &connection, true, stamps.0, stamps.1, &cut)?;
        assert_eq!(built_parts, parts, "{digits} digits, {rows} rows");
        assert_eq!(built(&connection)?, whole, "{digits} digits, {rows} rows");
    }
    // The 시도's tables have their names back and nothing of the split is left.
    let left: i64 = connection.query_row(
        "SELECT count(*) FROM duckdb_tables() WHERE table_name = 'build_part' \
           OR ends_with(table_name, '__region')",
        [],
        |row| row.get(0),
    )?;
    assert_eq!((left, views()?), (0, of_the_read));
    Ok(())
}

#[test]
fn a_partial_run_builds_only_the_parts_its_targets_name() -> anyhow::Result<()> {
    use crate::kind_versions_parts::{build_cut, Cut};
    let connection = Connection::open_in_memory()?;
    load(&connection, &rows())?;
    crate::kind_versions_stage::read_for_test(folder()?, &connection, EDITION, "")?;
    connection.execute_batch(
        "CREATE OR REPLACE TABLE targets AS SELECT 'P-MOVED' AS place_id, '9999910200' AS place_unit;",
    )?;
    let parts = build_cut(
        folder()?,
        &connection,
        false,
        "999990000000000002",
        "2099-03-02T00:00:00Z",
        &Cut { digits: 5, rows: 1 },
    )?;
    assert_eq!(parts, 1);
    let rows = built(&connection)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, MOVED);
    Ok(())
}

/// The largest part production holds, under a quarter of production's memory.
///
/// 2026-11-24, `silver.land_ownership`: the largest 시군구 of a release has 1,299,963 owner rows
/// (경기 as a whole 15,345,613, which passed the session's 4.3 GiB four times on 2026-11-23). A
/// synthetic 시군구 of that many rows, four owners a parcel, must build inside 1 GiB; a build that
/// went back to one statement a 시도, or a statement that holds more than its part, fails here
/// before it fails in production.
#[test]
fn the_largest_sigungu_builds_inside_a_gibibyte() -> anyhow::Result<()> {
    use crate::kind_versions_stage::build_in_parts;
    const PARCELS: i64 = 325_000;
    const OWNERS_A_PARCEL: i64 = 4;
    let spill = tempfile::tempdir()?;
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(&format!(
        "SET memory_limit = '1GiB'; SET temp_directory = '{}'; SET threads = 4;",
        spill
            .path()
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/")
    ))?;
    // A place id as long as production's.
    connection.execute_batch(&format!(
        "CREATE TABLE served AS \
           SELECT lpad(CAST(parcel AS VARCHAR), 36, '0') AS place_id, '9999910100' AS place_unit, \
             '9999910100' || lpad(CAST(parcel AS VARCHAR), 9, '0') AS pnu \
           FROM range({PARCELS}) t(parcel); \
         CREATE TABLE owners AS \
           SELECT s.place_id, s.place_unit, CAST(NULL AS VARCHAR) AS collective_building_serial_no, \
             '202610' AS base_year_month, '20261001' AS data_reference_date, \
             lpad(CAST(owner AS VARCHAR), 6, '0') AS co_owner_serial_no, \
             '01' AS ownership_kind_code, '개인' AS ownership_kind_name, \
             CAST(NULL AS VARCHAR) AS state_agency_kind_code, \
             CAST(NULL AS VARCHAR) AS state_agency_kind_name, \
             '03' AS ownership_change_reason_code, '매매' AS ownership_change_reason, \
             '20200101' AS ownership_changed_on, {OWNERS_A_PARCEL} AS co_owner_count, \
             CAST(NULL AS INTEGER) AS source_row_count \
           FROM served s, range({OWNERS_A_PARCEL}) o(owner);"
    ))?;
    folder()?.create_built(&connection)?;
    let parts = build_in_parts(
        folder()?,
        &connection,
        true,
        "999990000000000001",
        "2099-03-01T00:00:00Z",
    )?;
    assert_eq!(parts, 1, "every synthetic parcel is in one 시군구");
    let (documents, owners): (i64, i64) = connection.query_row(
        "SELECT count(*), CAST(sum(owner_total) AS BIGINT) FROM built",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((documents, owners), (PARCELS, PARCELS * OWNERS_A_PARCEL));
    Ok(())
}
