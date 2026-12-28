//! The parcel document's land part on synthetic inputs (PNUs under `99999`): each section's rules, the
//! current rows chosen per 시도 (an older release and a removal marker), a renumbered code on the served
//! parcel, an unserved PNU left out, the refusals and the partial diff.

use std::collections::BTreeMap;

use anyhow::Context;
use duckdb::Connection;
use serde_json::{json, Value};

use super::super::current_names;
use crate::{
    dataset_stage::DatasetStage,
    kind_versions_stage::{
        changed_for_test, ensure_no_commit_tables, read_for_test, KindVersionsStage,
    },
};

const EDITION: &str = "synthetic__parcel-209906";
const P1: &str = "9999910100100010000";
const P2: &str = "9999910100100020000";
/// The served parcel the code change table renumbers `9999910200…` into.
const P3: &str = "9999910300100010000";
const OLD_CODE_PNU: &str = "9999910200100010000";
const P4: &str = "9999910100100040000";
const UNSERVED: &str = "9999910100100030000";

/// The stage of the folder these rules are the documents of.
fn folder() -> anyhow::Result<&'static DatasetStage> {
    crate::dataset_folders::stage("by-pnu/parcel-land")
}

/// The lane's bake reads the numbers at the snapshot the documents' commit pins.
#[test]
fn the_documents_commit_pins_the_numbers_they_are_found_by() -> anyhow::Result<()> {
    let numbers = lakehouse_domain::GOLD_PLACE_NUMBER.table_name.as_str();
    assert!(folder()?.inputs().contains(&numbers));
    Ok(())
}

const ROAD_ADDRESS_TABLES: &str = "\
CREATE OR REPLACE TABLE silver_juso_road_address (pnu VARCHAR, road_address_management_no VARCHAR, \
  road_name VARCHAR, underground BOOLEAN, building_main_no INTEGER, building_sub_no INTEGER, \
  source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP, row_state VARCHAR); \
CREATE OR REPLACE TABLE silver_juso_related_lot (pnu VARCHAR, road_address_management_no VARCHAR, \
  source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP, row_state VARCHAR);";

/// Every input of the document, as local tables (`Source::Local`), with `extra` statements after.
fn load(connection: &Connection, extra: &str) -> anyhow::Result<()> {
    let places = crate::place_id_join::test_places(&[P1, P2, P3, P4], &[UNSERVED]);
    connection.execute_batch(ROAD_ADDRESS_TABLES)?;
    connection.execute_batch(&format!(
        r"
{places}
CREATE OR REPLACE TABLE silver_legal_dong_code_change (kind VARCHAR, old_code VARCHAR, new_code VARCHAR,
  level VARCHAR, effective_date VARCHAR, source VARCHAR);
INSERT INTO silver_legal_dong_code_change VALUES
  ('pair', '9999910200', '9999910300', 'eupmyeondong', '2099-01-01', 'official:x');
CREATE OR REPLACE TABLE silver_land_use_zone_code (ucode VARCHAR, parent_ucode VARCHAR,
  ingested_at_utc TIMESTAMP, row_state VARCHAR);
INSERT INTO silver_land_use_zone_code VALUES ('UQA100', '000000', TIMESTAMP '2099-01-01', NULL),
  ('UQA110', ' UQA100 ', TIMESTAMP '2099-01-01', NULL), ('UQB001', NULL, TIMESTAMP '2099-01-01', NULL),
  ('UQA001', NULL, TIMESTAMP '2099-01-01', NULL), ('UQZ999', '000000', TIMESTAMP '2099-01-01', NULL),
  ('UQC110', 'UQC001', TIMESTAMP '2099-01-01', NULL), ('UQC001', NULL, TIMESTAMP '2099-01-01', NULL),
  ('UQD001', NULL, TIMESTAMP '2099-01-01', NULL);
CREATE OR REPLACE TABLE silver_land_use_plan (pnu VARCHAR, inclusion_code VARCHAR, zone_code VARCHAR,
  zone_name VARCHAR, remark VARCHAR, source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP, row_state VARCHAR);
INSERT INTO silver_land_use_plan VALUES
  ('{P1}', '1', 'UQA110', 'superseded', NULL, 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P1}', '2', 'UQA110', ' 제2종 ', NULL, 's2', TIMESTAMP '2099-02-01', NULL),
  ('{P1}', '1', 'UQA110', ' 제2종 ', NULL, 's2', TIMESTAMP '2099-02-01', NULL),
  ('{P1}', '1', 'UQB001', 'B', NULL, 's2', TIMESTAMP '2099-02-01', NULL),
  ('{P1}', '1', 'UQZ999', 'dies', NULL, 's2', TIMESTAMP '2099-02-01', NULL),
  ('{P1}', '3', 'UQA001', 'adjacent', ' note ', 's2', TIMESTAMP '2099-02-01', NULL),
  ('{P1}', '3', 'UQA001', 'adjacent', 'note', 's2', TIMESTAMP '2099-02-01', NULL),
  ('{P2}', '1', 'UQA001', 'removed later', NULL, 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P2}', '1', 'UQA001', 'removed later', NULL, 's2', TIMESTAMP '2099-02-01', 'removed'),
  ('{OLD_CODE_PNU}', '1', 'UQA100', ' ', NULL, 's2', TIMESTAMP '2099-02-01', NULL),
  ('{P4}', '1', 'UQC110', 'C', NULL, 's2', TIMESTAMP '2099-02-01', NULL),
  ('{UNSERVED}', '1', 'UQA100', 'x', NULL, 's2', TIMESTAMP '2099-02-01', NULL);
CREATE OR REPLACE TABLE silver_land_individual_price (pnu VARCHAR, base_year VARCHAR, base_month VARCHAR,
  price_per_m2 VARCHAR, announced_date VARCHAR, source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP,
  row_state VARCHAR);
INSERT INTO silver_land_individual_price VALUES
  ('{P1}', '2095', '1', '700', '2095-01-01', 's0', TIMESTAMP '2099-01-01', NULL),
  ('{P1}', '2097', '1', '0', '2097-01-01', 's0', TIMESTAMP '2099-01-01', NULL),
  ('{P1}', '2098', '1', '1000', '2098-01-01', 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P1}', ' 2099', '01', '900', ' ', 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P1}', '2099', '13', '5000', 'x', 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P1}', '2099', '12', '1.5', 'x', 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P2}', '2099', '1', '5', ' ', 's1', TIMESTAMP '2099-01-01', NULL);
CREATE OR REPLACE TABLE silver_land_characteristic (pnu VARCHAR, land_category VARCHAR, area_m2 DOUBLE,
  land_use_situation VARCHAR, terrain_height VARCHAR, terrain_shape VARCHAR, road_contact VARCHAR,
  source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP, row_state VARCHAR);
INSERT INTO silver_land_characteristic VALUES
  ('{P1}', '대', 10000000.0, '공업용', NULL, '정방형', '광대', 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P2}', '전', 0.0, NULL, NULL, NULL, NULL, 's1', TIMESTAMP '2099-01-01', NULL);
CREATE OR REPLACE TABLE silver_land_forest_ledger (pnu VARCHAR, land_category VARCHAR, area_m2 DOUBLE,
  ownership_kind_code VARCHAR, ownership_kind_name VARCHAR, co_owner_count INTEGER,
  source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP, row_state VARCHAR);
INSERT INTO silver_land_forest_ledger VALUES
  ('{P1}', '임', 5.5, '01', '개인', 2, 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P2}', '임', 3.0, '01', '개인', -1, 's1', TIMESTAMP '2099-01-01', NULL);
CREATE OR REPLACE TABLE silver_land_transfer_history (pnu VARCHAR, transfer_history_seq BIGINT,
  parcel_history_seq VARCHAR, reason_code VARCHAR, reason VARCHAR, moved_at VARCHAR, erased_at VARCHAR,
  land_category VARCHAR, area_m2 DOUBLE, closure_seq VARCHAR, source_snapshot_id VARCHAR,
  ingested_at_utc TIMESTAMP, row_state VARCHAR);
INSERT INTO silver_land_transfer_history VALUES
  ('{P1}', 1, '1', '10', '분할', '2098-01-01', NULL, '대', 12.0, NULL, 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P1}', 2, '1', '20', 'b', '2099-01-01', NULL, '대', 12.0, NULL, 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P1}', 2, ' 1 ', '20', 'a', '2099-01-01', NULL, '대', 12.0, NULL, 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P1}', 3, '1', '30', '합병', NULL, NULL, '대', 12.0, NULL, 's1', TIMESTAMP '2099-01-01', NULL);
CREATE OR REPLACE TABLE silver_land_right_registration (pnu VARCHAR, right_serial_no VARCHAR,
  building_name VARCHAR, dong_name VARCHAR, floor_name VARCHAR, ho_name VARCHAR, room_name VARCHAR,
  right_ratio VARCHAR, closure_kind_name VARCHAR, closure_kind_code VARCHAR, source_snapshot_id VARCHAR,
  ingested_at_utc TIMESTAMP, row_state VARCHAR);
INSERT INTO silver_land_right_registration VALUES
  ('{P1}', 'B', 'x', '101', NULL, NULL, NULL, '1/2', NULL, NULL, 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P1}', 'A', 'x', NULL, '', NULL, NULL, '1/2', NULL, NULL, 's1', TIMESTAMP '2099-01-01', NULL),
  ('{P1}', 'A', NULL, '', NULL, NULL, NULL, '1/2', NULL, NULL, 's1', TIMESTAMP '2099-01-01', NULL);
INSERT INTO silver_land_right_registration
  SELECT '{P2}', lpad(CAST(i AS VARCHAR), 4, '0'), NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 's1',
    TIMESTAMP '2099-01-01', NULL FROM range(201) t(i);
CREATE OR REPLACE TABLE silver_legal_dong_code (region_cd VARCHAR, full_name VARCHAR,
  status VARCHAR, snapshot_date DATE, lowest_name VARCHAR, ingested_at_utc TIMESTAMP);
INSERT INTO silver_legal_dong_code VALUES
  ('9999910100', '옛 이름', '존재', DATE '2099-01-01', '옛', TIMESTAMP '2099-01-01'),
  ('9999910100', ' 합성시 합성동 ', '존재', DATE '2099-02-01', '합성동', TIMESTAMP '2099-02-01'),
  ('9999910300', '합성시 새동', '존재', DATE '2099-02-01', NULL, TIMESTAMP '2099-02-01'),
  ('9999910200', '합성시 옛동', '폐지', DATE '2099-02-01', '옛동', TIMESTAMP '2099-02-01');
CREATE OR REPLACE TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, code VARCHAR,
  valid_from VARCHAR, valid_to VARCHAR, method VARCHAR, release_id VARCHAR, published_at_utc TIMESTAMPTZ,
  row_digest VARCHAR, version_seq BIGINT, row_state VARCHAR);
-- One line no served parcel holds: the place-id spool refuses a bridge without a parcel line.
INSERT INTO gold_place_id_bridge VALUES ('parcel', '99', 'synthetic-place', '9999999999999999999',
  '2099-01-01', NULL, NULL, 'synthetic-release', NULL, NULL, 1, NULL);
{extra}"
    ))?;
    Ok(())
}

/// The built rows as (pnu, every content column parsed when it is a document).
fn built(connection: &Connection) -> anyhow::Result<BTreeMap<String, Value>> {
    let rows: Vec<(String, String)> = connection
        .prepare("SELECT pnu, to_json(b)::VARCHAR FROM built b ORDER BY pnu")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    rows.into_iter()
        .map(|(pnu, text)| {
            let mut row: Value = serde_json::from_str(&text)?;
            if let Some(fields) = row.as_object_mut() {
                for (name, value) in fields.iter_mut() {
                    if let (true, Some(text)) = (name.ends_with("_json"), value.as_str()) {
                        *value = serde_json::from_str(text)?;
                    }
                }
            }
            Ok((pnu, row))
        })
        .collect()
}

fn build_all(connection: &Connection) -> anyhow::Result<BTreeMap<String, Value>> {
    let read = read_for_test(folder()?, connection, EDITION, "")?;
    assert_eq!(read.served_parcels, 4);
    folder()?.build(
        connection,
        true,
        "999990000000000001",
        "2099-03-01T00:00:00Z",
    )?;
    ensure_no_commit_tables(connection)?;
    built(connection)
}

#[test]
fn every_section_is_folded_as_the_spark_job_folds_it() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, "")?;
    let rows = build_all(&connection)?;
    // The unserved PNU has no row; the renumbered code's row lands on the served P3.
    assert_eq!(
        rows.keys().map(String::as_str).collect::<Vec<_>>(),
        [P1, P2, P4, P3]
    );
    let p1 = &rows[P1];
    // s2 replaced s1; UQA110 collapses to its lowest inclusion and trimmed name; the walk that dies
    // and the adjacent verdict are dropped; inclusion, then code, orders them.
    assert_eq!(
        p1["zonings_json"],
        json!([
            {"zone_code": "UQA110", "zone_name": "제2종", "anchor_code": "UQA100", "inclusion_code": "1"},
            {"zone_code": "UQB001", "zone_name": "B", "anchor_code": "UQB001", "inclusion_code": "1"}
        ])
    );
    // Every other line of the plan, each once: the verdict UQA110 dropped, a code of no 용도지역, 접함.
    assert_eq!(
        p1["regulations_json"],
        json!([
            {"zone_code": "UQZ999", "zone_name": "dies", "inclusion_code": "1", "remark": null},
            {"zone_code": "UQA110", "zone_name": "제2종", "inclusion_code": "2", "remark": null},
            {"zone_code": "UQA001", "zone_name": "adjacent", "inclusion_code": "3", "remark": "note"}
        ])
    );
    // The newest valid price: month 13 is skipped; the price `1.5` is 1, as Spark's cast reads it. A year the source
    // writes 0 for is not told, nor one it has no row of.
    assert_eq!(
        p1["price_json"],
        json!({"price_per_m2": 1, "base_year": 2099, "base_month": 12, "announced_date": "x", "history": [
            {"base_year": 2099, "price_per_m2": 1}, {"base_year": 2098, "price_per_m2": 1000},
            {"base_year": 2095, "price_per_m2": 700}
        ]})
    );
    assert_eq!(p1["characteristics_json"]["area_m2"], json!(10_000_000.0));
    assert_eq!(p1["characteristics_json"]["terrain_height"], Value::Null);
    assert_eq!(
        p1["forest_ledger_json"],
        json!({"land_category": "임", "area_m2": 5.5, "ownership_kind": "01",
               "ownership_kind_name": "개인", "co_owner_count": 2})
    );
    // One entry per (seq, trimmed parcel seq), the smallest reason kept; newest move first, a missing
    // one last.
    let transfers = p1["transfer_history_json"]
        .as_array()
        .context("a list")?
        .iter()
        .map(|entry| (entry["history_seq"].clone(), entry["reason"].clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        transfers,
        [
            (json!(2), json!("a")),
            (json!(1), json!("분할")),
            (json!(3), json!("합병"))
        ]
    );
    // A blank designation is ''; of A's two rows the one without a building name is kept; A before B.
    let rights = p1["land_rights_json"].as_array().context("a list")?;
    assert_eq!(rights.len(), 2);
    assert_eq!(rights[0]["right_serial_no"], "A");
    assert_eq!(rights[0]["building_name"], Value::Null);
    assert_eq!(rights[0]["dong_name"], "");
    assert_eq!(rights[1]["dong_name"], "101");
    assert_eq!(p1["land_right_total"], 2);
    assert_eq!(
        p1["legal_dong_json"],
        json!({"name": "합성시 합성동", "lowest_name": "합성동"})
    );
    for absent in ["kind", "area_m2", "lineage_json", "attached_via_json"] {
        assert_eq!(p1[absent], Value::Null, "{absent}");
    }

    let p2 = &rows[P2];
    // A blank announcement date is null.
    assert_eq!(
        p2["price_json"],
        json!({"price_per_m2": 5, "base_year": 2099, "base_month": 1, "announced_date": null,
               "history": [{"base_year": 2099, "price_per_m2": 5}]})
    );
    // Its plan's newest version is a removal marker; its area 0 and negative co-owners are invalid.
    assert_eq!(p2["zonings_json"], json!([]));
    // Nothing of the parcel in the plan is no list; a plan its 용도지역 says whole is an empty one.
    assert_eq!(p2["regulations_json"], Value::Null);
    assert_eq!(rows[P4]["regulations_json"], json!([]));
    assert_eq!(p2["characteristics_json"], Value::Null);
    assert_eq!(p2["forest_ledger_json"], Value::Null);
    assert_eq!(p2["transfer_history_json"], json!([]));
    // The first 200 of 201 rights, all counted.
    let rights = p2["land_rights_json"].as_array().context("a list")?;
    assert_eq!(rights.len(), 200);
    assert_eq!(rights[0]["right_serial_no"], "0000");
    assert_eq!(p2["land_right_total"], 201);

    let p3 = &rows[P3];
    assert_eq!(
        p3["zonings_json"],
        json!([{"zone_code": "UQA100", "zone_name": null, "anchor_code": "UQA100", "inclusion_code": "1"}])
    );
    assert_eq!(
        p3["legal_dong_json"],
        json!({"name": "합성시 새동", "lowest_name": null})
    );
    Ok(())
}

/// A parcel names the addresses it is the 대표지번 of, then those it is a further lot of: one of both ways once, one
/// whose address is gone not at all, and one written under its old number too.
#[test]
fn a_parcel_names_every_road_address_on_it() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    let addresses = format!(
        "INSERT INTO silver_juso_road_address VALUES \
           ('{P1}', 'a', '가상로', false, 12, 3, 's1', TIMESTAMP '2099-01-01', NULL), \
           ('{P2}', 'b', '나상로', true, 7, 0, 's1', TIMESTAMP '2099-01-01', NULL), \
           ('{P2}', 'c', '없앤로', false, 1, 0, 's1', TIMESTAMP '2099-01-01', NULL), \
           ('{P2}', 'c', '없앤로', false, 1, 0, 's2', TIMESTAMP '2099-02-01', 'removed'); \
         INSERT INTO silver_juso_related_lot VALUES \
           ('{P1}', 'a', 's1', TIMESTAMP '2099-01-01', NULL), \
           ('{P1}', 'b', 's1', TIMESTAMP '2099-01-01', NULL), \
           ('{P1}', 'c', 's1', TIMESTAMP '2099-01-01', NULL), \
           ('{OLD_CODE_PNU}', 'a', 's1', TIMESTAMP '2099-01-01', NULL);"
    );
    load(&connection, &addresses)?;
    let rows = build_all(&connection)?;
    let address = |road, underground, main, sub, representative| {
        json!({"road_name": road, "underground": underground, "building_main_no": main,
               "building_sub_no": sub, "representative_lot": representative})
    };
    assert_eq!(
        rows[P1]["road_addresses_json"],
        json!([
            address("가상로", false, 12, 3, true),
            address("나상로", true, 7, 0, false)
        ])
    );
    assert_eq!(
        rows[P2]["road_addresses_json"],
        json!([address("나상로", true, 7, 0, true)])
    );
    assert_eq!(
        rows[P3]["road_addresses_json"],
        json!([address("가상로", false, 12, 3, false)])
    );
    assert_eq!(rows[P4]["road_addresses_json"], json!([]));
    Ok(())
}

/// Each year is told by its own newest edition, whenever that arrived: a year keeps its later price of two, a year's
/// newer edition alone moves it, and a parcel renumbered by a code change keeps the years told under its old number.
#[test]
fn a_parcel_keeps_its_price_of_every_year() -> anyhow::Result<()> {
    let insert = |rows: &str| format!("INSERT INTO silver_land_individual_price VALUES {rows};");
    let before = insert(
        "('9999910200100010000', '1990', '1', '40', NULL, 's2', TIMESTAMP '2099-02-02', NULL), \
         ('9999910200100010000', '2097', '1', '60', NULL, 's1', TIMESTAMP '2099-01-01', NULL), \
         ('9999910200100010000', '2097', '1', '61', NULL, 's2', TIMESTAMP '2099-02-01', NULL), \
         ('9999910200100010000', '2097', '7', '65', NULL, 's2', TIMESTAMP '2099-02-01', NULL), \
         ('9999910200100010000', '2098', '1', '70', NULL, 's1', TIMESTAMP '2099-01-01', NULL), \
         ('9999910200100010000', '2098', '1', '70', NULL, 's2', TIMESTAMP '2099-02-01', 'removed'), \
         ('9999910300100010000', '2099', '1', '90', NULL, 's2', TIMESTAMP '2099-02-01', NULL)",
    );
    let connection = Connection::open_in_memory()?;
    load(&connection, &before)?;
    let rows = build_all(&connection)?;
    assert_eq!(
        rows[P3]["price_json"]["history"],
        json!([
            {"base_year": 2099, "price_per_m2": 90}, {"base_year": 2097, "price_per_m2": 65},
            {"base_year": 1990, "price_per_m2": 40}
        ])
    );

    // A new release names the parcels it prices, and no other.
    let after = format!(
        "{before}{}",
        insert(
            "('9999910300100010000', '2100', '1', '95', NULL, 's3', TIMESTAMP '2099-03-01', NULL)"
        )
    );
    assert_eq!(moved_parcels(&before, &before)?, Vec::<String>::new());
    assert_eq!(moved_parcels(&before, &after)?, [P3]);
    Ok(())
}

/// Between two reads, a changed row, a zone code whose anchor moved and a 법정동 whose name moved
/// name their PNUs; the rest is not rebuilt.
#[test]
fn a_partial_run_names_the_parcels_whose_inputs_moved() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, "")?;
    read_for_test(folder()?, &connection, EDITION, "_old")?;
    load(
        &connection,
        &format!(
            "INSERT INTO silver_land_individual_price VALUES ('{P1}', '2100', '1', '1', NULL, 's3', \
               TIMESTAMP '2099-03-01', NULL); \
             UPDATE silver_land_use_zone_code SET parent_ucode = 'UQD001' WHERE ucode = 'UQC110'; \
             UPDATE silver_legal_dong_code SET full_name = '합성시 다른동' \
               WHERE region_cd = '9999910300' AND snapshot_date = DATE '2099-02-01';"
        ),
    )?;
    read_for_test(folder()?, &connection, EDITION, "")?;
    assert_eq!(changed_for_test(folder()?, &connection)?, 3);
    let named: Vec<String> = connection
        .prepare("SELECT pnu FROM targets ORDER BY pnu")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(named, [P1, P4, P3]);
    folder()?.build(
        &connection,
        false,
        "999990000000000002",
        "2099-03-02T00:00:00Z",
    )?;
    let rows = built(&connection)?;
    assert_eq!(
        rows.keys().map(String::as_str).collect::<Vec<_>>(),
        [P1, P4, P3]
    );
    assert_eq!(rows[P1]["price_json"]["base_year"], 2100);
    assert_eq!(rows[P4]["zonings_json"][0]["anchor_code"], "UQD001");
    assert_eq!(rows[P3]["legal_dong_json"]["name"], "합성시 다른동");
    Ok(())
}

/// A served PNU under a superseded code takes its place's latest official name.
///
/// A served PNU under a code that no longer exists takes the
/// name of the one code its place stands under now, read from the bridge's current rows (the older
/// open version of its line is not its line); a place with no open line, or with several, keeps its
/// own code and finds no current name, and the gate counts it.
#[test]
fn a_served_parcel_under_a_superseded_code_takes_its_place_s_latest_official_name(
) -> anyhow::Result<()> {
    const RELABELLED: &str = "9999910400100050000";
    const RELABELLED_NOW: &str = "9999910500100050000";
    const RETIRED: &str = "9999910400100060000";
    const SPLIT: &str = "9999910400100070000";
    let connection = Connection::open_in_memory()?;
    let places = crate::place_id_join::test_place_rows("current", &[RELABELLED, RETIRED, SPLIT]);
    load(
        &connection,
        &format!(
            r"
{places}
INSERT INTO silver_legal_dong_code VALUES
  ('9999910400', '합성시 사라진동', '폐지', DATE '2099-02-01', '사라진동', TIMESTAMP '2099-02-01'),
  ('9999910500', '합성구 이어진동', '존재', DATE '2099-02-01', '이어진동', TIMESTAMP '2099-02-01');
INSERT INTO gold_place_id_bridge VALUES
  ('parcel', 's', 'pl-r', '{RELABELLED}', '2099-01-01', NULL, NULL, 'r1', NULL, NULL, 1, NULL),
  ('parcel', 's', 'pl-r', '{RELABELLED}', '2099-01-01', '2099-02-01', 'code_change_official', 'r2', NULL,
    NULL, 2, NULL),
  ('parcel', 's', 'pl-r', '{RELABELLED_NOW}', '2099-02-01', NULL, 'code_change_official', 'r2', NULL, NULL,
    2, NULL),
  ('parcel', 's', 'pl-x', '{RETIRED}', '2099-01-01', '2099-02-01', NULL, 'r2', NULL, NULL, 2, NULL),
  ('parcel', 's', 'pl-s', '{SPLIT}', '2099-01-01', '2099-02-01', NULL, 'r2', NULL, NULL, 2, NULL),
  ('parcel', 's', 'pl-s', '9999910500100080000', '2099-02-01', NULL, NULL, 'r2', NULL, NULL, 2, NULL),
  ('parcel', 's', 'pl-s', '9999910500100090000', '2099-02-01', NULL, NULL, 'r2', NULL, NULL, 2, NULL);
"
        ),
    )?;
    let read = read_for_test(folder()?, &connection, EDITION, "")?;
    assert_eq!(read.served_parcels, 7);
    folder()?.build(
        &connection,
        true,
        "999990000000000001",
        "2099-03-01T00:00:00Z",
    )?;
    assert_eq!(
        current_names(&connection, "legal_dongs", false)?,
        [("99".to_owned(), 7, 1, 2)]
    );
    ensure_no_commit_tables(&connection)?;
    let rows = built(&connection)?;
    assert_eq!(
        rows[RELABELLED]["legal_dong_json"],
        json!({"name": "합성구 이어진동", "lowest_name": "이어진동"})
    );
    assert_eq!(rows[RETIRED]["legal_dong_json"], Value::Null);
    assert_eq!(rows[SPLIT]["legal_dong_json"], Value::Null);
    assert_eq!(rows[P3]["legal_dong_json"]["name"], "합성시 새동");
    Ok(())
}

#[test]
fn a_zone_is_listed_under_the_anchor_its_code_s_walk_reaches() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    // Beside the made-up inputs' own codes: a walk longer than the bound, one just inside it, a loop, a code listed twice
    // with two parents, and a parent that is no code of the list but is an anchor.
    let chain = |name: &str, steps: usize| -> String {
        (0..steps)
            .map(|step| {
                let parent = if step + 1 == steps {
                    "UQA100".to_owned()
                } else {
                    format!("{name}{}", step + 1)
                };
                format!("('{name}{step}', '{parent}', TIMESTAMP '2099-01-01', NULL), ")
            })
            .collect::<Vec<_>>()
            .concat()
    };
    let codes = format!(
        "{}{}('LOOP1', 'LOOP2', TIMESTAMP '2099-01-01', NULL), ('LOOP2', 'LOOP1', TIMESTAMP '2099-01-01', NULL), \
         ('TWICE', 'UQA100', TIMESTAMP '2099-01-01', NULL), ('TWICE', 'UQB001', TIMESTAMP '2099-01-01', NULL), \
         ('LISTED', ' UQA400 ', TIMESTAMP '2099-01-01', NULL)",
        chain("IN", 15),
        chain("OUT", 16)
    );
    let on_parcel = ["IN0", "OUT0", "LOOP1", "TWICE", "LISTED"]
        .map(|code| {
            format!("('9999910100100040000', '2', '{code}', ' {code} ', NULL, 's2', TIMESTAMP '2099-02-01', NULL)")
        })
        .join(", ");
    load(
        &connection,
        &format!(
            "INSERT INTO silver_land_use_zone_code VALUES {codes}; INSERT INTO silver_land_use_plan VALUES {on_parcel};"
        ),
    )?;
    let held = build_all(&connection)?[P4]["zonings_json"].to_string();
    for (code, anchored) in [
        ("IN0", true),
        ("OUT0", false),
        ("LOOP1", false),
        ("TWICE", true),
        ("LISTED", true),
    ] {
        assert_eq!(
            held.contains(&format!("\"{code}\"")),
            anchored,
            "{code}: {held}"
        );
    }
    Ok(())
}

/// The parcels a partial run builds again between two reads, the made-up inputs with `before` and with `after`.
fn moved_parcels(before: &str, after: &str) -> anyhow::Result<Vec<String>> {
    let connection = Connection::open_in_memory()?;
    load(&connection, before)?;
    read_for_test(folder()?, &connection, EDITION, "_old")?;
    load(&connection, after)?;
    read_for_test(folder()?, &connection, EDITION, "")?;
    changed_for_test(folder()?, &connection)?;
    let named = connection
        .prepare("SELECT pnu FROM targets ORDER BY pnu")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(named)
}

#[test]
fn a_code_whose_anchor_moved_names_the_parcels_that_hold_it() -> anyhow::Result<()> {
    // One code of the parcel's own, and one between it and its anchor that no parcel holds.
    const BETWEEN: &str = "\
        UPDATE silver_land_use_zone_code SET parent_ucode = 'UQC100' WHERE ucode = 'UQC110'; \
        INSERT INTO silver_land_use_zone_code VALUES ('UQC100', 'UQC001', TIMESTAMP '2099-01-01', NULL);";
    for moved in ["UQC110", "UQC100"] {
        let after = format!(
            "{BETWEEN} UPDATE silver_land_use_zone_code SET parent_ucode = 'UQD001' WHERE ucode = '{moved}';"
        );
        assert_eq!(moved_parcels(BETWEEN, &after)?, [P4], "{moved}");
    }
    Ok(())
}

/// The bridge says the place of the first parcel stands under a code of another 법정동 now.
const RENUMBERED: &str = "\
    INSERT INTO gold_place_id_bridge VALUES \
      ('parcel', '99', 'moved', '9999910100100010000', '2098-01-01', '2099-01-01', NULL, 'r', NULL, NULL, 1, NULL), \
      ('parcel', '99', 'moved', '9999910300100990000', '2099-01-01', NULL, NULL, 'r', NULL, NULL, 1, NULL);";
const RENAMED: &str = "\
    UPDATE silver_legal_dong_code SET full_name = '합성시 다른동' \
      WHERE region_cd = '9999910300' AND snapshot_date = DATE '2099-02-01';";

#[test]
fn a_moved_name_or_official_number_names_its_parcels() -> anyhow::Result<()> {
    for (before, after, expected) in [
        ("", RENAMED.to_owned(), vec![P3]),
        ("", RENUMBERED.to_owned(), vec![P1]),
        // The name moved for the parcel that stands in the 동 and for the one numbered into it.
        (RENUMBERED, format!("{RENUMBERED}{RENAMED}"), vec![P1, P3]),
    ] {
        assert_eq!(moved_parcels(before, &after)?, expected);
    }
    Ok(())
}

#[test]
fn two_rows_of_a_parcel_and_a_transfer_without_its_sequence_are_refused() -> anyhow::Result<()> {
    for (extra, refusal) in [
        (
            "INSERT INTO silver_land_characteristic FROM silver_land_characteristic WHERE area_m2 > 0;",
            "토지특성",
        ),
        (
            "INSERT INTO silver_land_forest_ledger FROM silver_land_forest_ledger WHERE co_owner_count > 0;",
            "임야대장",
        ),
        (
            "INSERT INTO silver_land_transfer_history VALUES ('9999910100100010000', 9, ' ', '1', 'x', NULL, NULL, \
             '대', 1.0, NULL, 's1', TIMESTAMP '2099-01-01', NULL);",
            "토지이동이력",
        ),
    ] {
        let connection = Connection::open_in_memory()?;
        load(&connection, extra)?;
        let Err(why) = build_all(&connection) else {
            anyhow::bail!("{refusal}: taken");
        };
        assert!(format!("{why:#}").contains(refusal), "{why:#}");
    }
    Ok(())
}
