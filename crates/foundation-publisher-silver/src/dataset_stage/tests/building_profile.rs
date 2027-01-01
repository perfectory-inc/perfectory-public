//! The building folder on synthetic registers (PNUs under `99999`): what a document says of its titles, floors and units, a
//! partial run builds what a whole one would, a parcel's buildings are its place's under any number it has held, and a
//! number no place holds is in no document.
//!
//! But for the documents spelled out, the rows are picks of [`ROWS`]'s lists, so links with evidence, without it, refused and naming an application all occur.

use std::collections::{BTreeMap, BTreeSet};

use duckdb::Connection;
use serde_json::{json, Value};

use crate::{
    dataset_stage::{contract, DatasetStage},
    duckdb_parquet_stage::{duckdb_type, open_engine},
    input_source::Source,
    kind_versions_stage::{partial_for_test, read_for_test, KindVersionsStage},
    place_door::test_codes,
};

pub(super) const EDITION: &str = "synthetic__parcel-209906";
pub(super) const TITLES: &str = "silver.building_register_title";
pub(super) const UNITS: &str = "silver.building_register_unit";
const FLOORS: &str = "silver.building_register_floor";
const AREAS: &str = "silver.building_register_unit_area";
const SEWAGE: &str = "silver.building_register_sewage_facility";
const SITES: &str = "silver.building_register_master";
pub(super) const NUMBERS: &str = "gold.place_number";
pub(super) const PRICES: &str = "silver.unit_official_price";
/// The number the first parcel stood under before, in the test that gives it one.
pub(super) const BEFORE: &str = "9999910100100990000";

pub(super) fn parcel(lot: u32) -> String {
    format!("999991010010{lot:03}0000")
}

pub(super) fn place(lot: u32) -> String {
    format!("place-{}", parcel(lot))
}

const ROWS: &str = "\
CREATE OR REPLACE TEMP MACRO pick(seed, choices) AS choices[1 + CAST(hash(seed) % len(choices) AS BIGINT)]; \
INSERT INTO silver_building_register_title BY NAME SELECT 't' || i AS mgm_bldrgst_pk, \
  pick('t1' || i, [@parcels@, NULL, ' 9999910100100020000 ', '9999910900100030000']) AS pnu, \
  pick('t2' || i, [' 02000 ', '', NULL, '01000']) AS purpose_code_raw, \
  pick('t3' || i, ['공동주택', NULL, '공장']) AS purpose_name_raw, pick('t4' || i, ['11', NULL]) AS structure_code_raw, \
  pick('t5' || i, ['철근', '']) AS structure_name_raw, pick('t6' || i, [0.0, 120.5, NULL, 33.25]) AS floor_area_m2, \
  pick('t7' || i, [5, NULL, 2]) AS ground_floor_count, pick('t8' || i, [NULL, 1]) AS basement_floor_count, \
  pick('t9' || i, [1999, NULL]) AS approval_year, pick('ta' || i, [0, 7, NULL]) AS outdoor_self_parking_count, \
  pick('tb' || i, ['main', 'main', 'annex', 'unknown', NULL]) AS main_or_annex_kind, pick('tc' || i, [55.5, NULL]) AS building_coverage_ratio \
  FROM range(40) rows(i); \
INSERT INTO silver_building_register_master BY NAME SELECT 's' || i AS mgmt_key, pick('m1' || i, [@parcels@]) AS pnu, \
  pick('m2' || i, ['12', '0', '34', NULL]) AS parking_count, pick('m3' || i, ['900.5', '0', NULL]) AS total_floor_area_m2 \
  FROM range(12) rows(i); \
INSERT INTO silver_building_register_floor BY NAME SELECT 't' || (i % 44) AS mgm_bldrgst_pk, \
  'f' || i AS floor_row_id, pick('f1' || i, ['ground', 'basement', 'rooftop', NULL]) AS floor_kind, \
  pick('f2' || i, [1, 2, NULL]) AS floor_number, i % 5 AS floor_index, \
  pick('f3' || i, ['1층', NULL]) AS floor_display_ko FROM range(150) rows(i); \
INSERT INTO silver_building_register_sewage_facility BY NAME SELECT 'h' || (100 + i) AS mgmt_key, 't' || (i % 44) AS mgm_bldrgst_pk, \
  pick('s1' || i, ['부패탱크방법', NULL]) AS mode_cd_nm, pick('s2' || i, ['50', '0', NULL]) AS capa_psper \
  FROM range(120) rows(i); \
INSERT INTO silver_building_register_unit BY NAME SELECT 'u' || i AS mgm_bldrgst_pk, \
  pick('u1' || i, [@parcels@, NULL, '9999910900100070000']) AS pnu, \
  pick('u2' || i, ['t' || (i % 42), 't' || (i % 42), 't' || (i % 42), NULL, '', ' t1 ']) AS building_mgm_bldrgst_pk, \
  pick('u3' || i, ['가동', NULL]) AS dong_join_name, pick('u4' || i, ['가동', '나동', NULL]) AS dong_name_raw, \
  pick('u5' || i, ['102호', NULL]) AS unit_label_ko, pick('u6' || i, ['101', NULL]) AS unit_name_raw, \
  pick('u7' || i, [1, 2, NULL]) AS floor_number, pick('u8' || i, ['ground', 'basement', 'rooftop']) AS floor_kind, \
  pick('u9' || i, ['r', 'r', 'r', NULL, ' ']) AS unit_row_id, \
  pick('ua' || i, ['parent_key', 'parent_key', 'parent_key', 'steward', NULL]) AS building_link_method, \
  pick('ub' || i, ['record', 'record', NULL, '']) AS building_link_source_record_id, \
  pick('uc' || i, [repeat('a', 64), repeat('a', 64), 'short', NULL]) AS building_link_input_sha256, \
  pick('ud' || i, [NULL, NULL, NULL, 'refused', ' ']) AS building_link_reason, \
  pick('ue' || i, [NULL, NULL, NULL, '@application@', '00000000-0000-0000-0000-000000000000']) \
    AS normalization_application_id FROM range(1500) rows(i); \
INSERT INTO silver_building_register_unit_area BY NAME SELECT \
  pick('a1' || i, ['u' || (i % 1500), 'u' || (i % 1500), 't' || (i % 44)]) AS mgm_bldrgst_pk, 'a' || i AS area_row_id, \
  pick('a2' || i, ['exclusive', 'common']) AS area_kind, pick('a3' || i, [30.25, 10.5, 4.0]) AS area_m2, \
  pick('a4' || i, ['주거', '창고', ' ', NULL, '계단실']) AS usage_name_raw, \
  pick('a5' || i, ['철근', '철골', NULL]) AS structure_name_raw, pick('a6' || i, ['ground', 'rooftop']) AS floor_kind \
  FROM range(3000) rows(i); \
INSERT INTO silver_unit_official_price BY NAME SELECT 'u' || (i % 1550) AS mgm_bldrgst_pk, \
  '20' || (10 + i // 1550) || '0101' AS base_date, CAST(100 * (1 + i % 7) AS BIGINT) AS price_won \
  FROM range(3000) rows(i);";

const APPLICATION: &str = "12345678-1234-1234-1234-123456789abc";

/// The inputs, then `change`. The registers write the third and the seventh parcel by their number of before their 동
/// was renumbered too, and the first has stood under `before`.
pub(super) fn setup(connection: &Connection, before: &[&str], change: &str) -> anyhow::Result<()> {
    let parcels: Vec<String> = (1..=8).map(parcel).collect();
    let places: Vec<String> = (1..=8).map(place).collect();
    let mut numbers: Vec<Vec<&str>> = parcels.iter().map(|pnu| vec![pnu.as_str()]).collect();
    numbers[0].extend(before);
    numbers[2].push("9999910900100030000");
    numbers[6].push("9999910900100070000");
    // A place is born under the 동 of the first number it held.
    let standing: Vec<_> = places
        .iter()
        .zip(&numbers)
        .map(|(place, held)| (place.as_str(), &held[held.len() - 1][..10], held.as_slice()))
        .collect();
    let mut tables = String::new();
    for table in [TITLES, SITES, UNITS, FLOORS, AREAS, SEWAGE, PRICES] {
        let columns = contract(table)?
            .columns
            .iter()
            .map(|column| {
                let kind = duckdb_type(column.logical_type).unwrap_or("VARCHAR");
                format!("{} {kind}", column.name)
            })
            .collect::<Vec<_>>()
            .join(", ");
        let name = table.replace('.', "_");
        tables += "CREATE OR REPLACE TABLE ";
        tables += &[name.as_str(), " (", &columns, ");"].concat();
    }
    let listed = parcels
        .iter()
        .map(|pnu| format!("'{pnu}'"))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(connection.execute_batch(&format!(
        "{places} {tables} {rows} {change}",
        places = crate::place_door::test_places(&standing),
        rows = ROWS
            .replace("@parcels@", &listed)
            .replace("@application@", APPLICATION),
    ))?)
}

fn folder() -> anyhow::Result<&'static DatasetStage> {
    crate::dataset_folders::stage("by-pnu/building-profile")
}

/// Each built place's documents, the number it shows and its digest.
type Row = (String, String, String, String);
type Rows = BTreeMap<String, Row>;

fn built(connection: &Connection) -> anyhow::Result<Rows> {
    Ok(connection
        .prepare(
            "SELECT place_id, buildings_json, unlinked_units_json, pnu, row_digest FROM built",
        )?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                (row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?),
            ))
        })?
        .collect::<Result<_, _>>()?)
}

fn build(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    all: bool,
) -> anyhow::Result<Rows> {
    stage.build(
        connection,
        all,
        "999990000000000001",
        "2099-01-01T00:00:00Z",
    )?;
    built(connection)
}

/// Every document `stage` builds of the inputs after `change`.
fn documents(stage: &dyn KindVersionsStage, before: &[&str], change: &str) -> anyhow::Result<Rows> {
    let connection = open_engine(None, None)?;
    setup(&connection, before, change)?;
    read_for_test(stage, &connection, EDITION, "")?;
    let rows = build(stage, &connection, true)?;
    crate::kind_versions_stage::ensure_no_commit_tables(&connection)?;
    Ok(rows)
}

#[test]
fn a_unit_is_under_a_building_by_its_source_row_alone() -> anyhow::Result<()> {
    let built = documents(folder()?, &[], "")?;
    assert_eq!(built.len(), 8);
    let all = |of: fn(&Row) -> &String| built.values().map(of).cloned().collect::<String>();
    let (linked, unlinked) = (all(|row| &row.0), all(|row| &row.1));
    assert!(linked.contains(r#""normalization_application_id":null"#));
    for reason in ["refused", "unverified_building_link_evidence", APPLICATION] {
        assert!(
            unlinked.contains(reason) && !linked.contains(reason),
            "{reason}"
        );
    }
    Ok(())
}

/// Two titles of the first parcel, two units of the second linked to the first of them, and a unit of the third whose link
/// has no evidence.
const SPELLED: &str = "\
DELETE FROM silver_building_register_title; DELETE FROM silver_building_register_floor; \
DELETE FROM silver_building_register_unit; DELETE FROM silver_building_register_unit_area; \
DELETE FROM silver_unit_official_price; DELETE FROM silver_building_register_sewage_facility; \
DELETE FROM silver_building_register_master; \
INSERT INTO silver_building_register_title BY NAME SELECT * FROM (VALUES \
  ('t2', '9999910100100010000', '집합', ' 02000 ', '공동주택', '11', '철근콘크리트구조', 0.0, 5, NULL, 2001), \
  ('t1', '9999910100100010000', '', '', NULL, NULL, NULL, 120.5, 2, 1, 1999)) \
  v(mgm_bldrgst_pk, pnu, register_kind_name_raw, purpose_code_raw, purpose_name_raw, structure_code_raw, structure_name_raw, floor_area_m2, \
    ground_floor_count, basement_floor_count, approval_year); \
INSERT INTO silver_building_register_unit BY NAME SELECT *, 'parent_key' AS building_link_method, \
  'record' AS building_link_source_record_id FROM (VALUES \
  ('u2', '9999910100100020000', 't1', '가동', '가동', '102호', NULL, 1, 'ground', 'r2', repeat('a', 64)), \
  ('u1', '9999910100100020000', 't1', '가동', '가동', NULL, '101', 2, 'basement', 'r1', repeat('a', 64)), \
  ('u3', '9999910100100030000', 't1', NULL, NULL, NULL, NULL, NULL, NULL, 'r3', 'short')) \
  v(mgm_bldrgst_pk, pnu, building_mgm_bldrgst_pk, dong_join_name, dong_name_raw, unit_label_ko, unit_name_raw, \
    floor_number, floor_kind, unit_row_id, building_link_input_sha256); \
INSERT INTO silver_building_register_floor BY NAME SELECT * FROM (VALUES \
  ('t1', 'f2', 'rooftop', 1, 3, '옥탑1층'), ('t1', 'f1', 'ground', 1, 1, '1층'), ('gone', 'f9', 'ground', 1, 1, '1층')) \
  v(mgm_bldrgst_pk, floor_row_id, floor_kind, floor_number, floor_index, floor_display_ko); \
INSERT INTO silver_building_register_sewage_facility BY NAME SELECT * FROM (VALUES \
  ('t2', '부패탱크방법', NULL, '10', NULL, 'h1')) \
  v(mgm_bldrgst_pk, mode_cd_nm, unit_gb_cd_nm, capa_psper, capa_lube, mgmt_key); \
INSERT INTO silver_building_register_unit_area BY NAME SELECT * FROM (VALUES \
  ('u1', 'a1', 'exclusive', 30.25, '주거', '철근', 'ground'), ('u1', 'a2', 'exclusive', 10.5, '창고', '철골', 'ground'), \
  ('u1', 'a3', 'common', 4.0, '계단실', NULL, 'rooftop'), ('t1', 'a4', 'common', 2.0, '물탱크', NULL, 'rooftop'), \
  ('u3', 'a5', 'common', 7.0, '기계실', NULL, 'rooftop')) \
  v(mgm_bldrgst_pk, area_row_id, area_kind, area_m2, usage_name_raw, structure_name_raw, floor_kind); \
INSERT INTO silver_unit_official_price BY NAME SELECT * FROM (VALUES ('u1', '20240101', 100), ('u1', '20250101', 120)) \
  v(mgm_bldrgst_pk, base_date, price_won);";

/// The members of `value` that `expected` names, so a failure shows each beside what it should be.
fn named(value: &Value, expected: &Value) -> Value {
    let names = expected
        .as_object()
        .into_iter()
        .flat_map(|object| object.keys());
    names
        .map(|name| (name.clone(), value[name].clone()))
        .collect()
}

#[test]
fn a_document_says_what_the_registers_say() -> anyhow::Result<()> {
    let built = documents(folder()?, &[], SPELLED)?;
    // The second parcel holds only units of the first one's building: a document with neither a building nor a unit.
    assert_eq!(
        built.keys().cloned().collect::<Vec<_>>(),
        [place(1), place(2), place(3)]
    );
    let second = &built[&place(2)];
    assert_eq!((second.0.as_str(), second.1.as_str()), ("[]", "[]"));
    let first = &built[&place(1)];
    assert_eq!(
        (first.1.as_str(), first.2.as_str()),
        ("[]", parcel(1).as_str())
    );
    let buildings: Value = serde_json::from_str(&first.0)?;
    assert_eq!(buildings.as_array().map(Vec::len), Some(2));

    // An empty code is null and a filled one trimmed, a floor area of 0 is null, an absent basement count 0; the rooftop
    // area is the title's own and its linked unit's, not the unlinked unit's; a floor of no title is in no document.
    let (t1, t2) = (&buildings[0], &buildings[1]);
    let expected = json!({"register_pk": "t1", "register_division_name": null, "purpose_code": null, "floor_area_m2": 120.5, "stories": 2,
        "below_ground_floors": 1, "built_year": 1999, "has_rooftop": true, "rooftop_area_m2": 6.0,
        "rooftop_usage": "계단실 · 물탱크", "parcel_id": place(1), "floors": [
            {"floor_row_id": "f1", "floor_kind": "ground", "floor_number": 1, "floor_index": 1, "floor_display_ko": "1층"},
            {"floor_row_id": "f2", "floor_kind": "rooftop", "floor_number": 1, "floor_index": 3,
             "floor_display_ko": "옥탑1층"}]});
    assert_eq!(named(t1, &expected), expected);
    let expected = json!({"register_pk": "t2", "register_division_name": "집합", "purpose_code": "02000", "purpose_name": "공동주택", "structure_code": "11",
        "structure_name": "철근콘크리트구조", "floor_area_m2": null, "stories": 5, "below_ground_floors": 0,
        "has_rooftop": false, "rooftop_area_m2": null, "rooftop_usage": "", "floors": [], "units": [], "sewage_facilities": []});
    assert_eq!(named(t2, &expected), expected);

    // The units by 동 and 호: the exclusive areas summed, the largest one's use and structure, the prices newest first.
    assert_eq!(t1["units"].as_array().map(Vec::len), Some(2));
    let expected = json!({"register_pk": "u1", "ho_name": "101", "dong_name": "가동", "building_name": "가동",
        "floor_label": "지하 2층", "exclusive_area_m2": 40.75, "usage_name": "주거", "structure_name": "철근",
        "official_price_history": [{"base_date": "20250101", "price_won": 120}, {"base_date": "20240101", "price_won": 100}],
        "parcel_id": place(2), "building_register_pk": "t1", "building_id": t1["id"]});
    let u1 = &t1["units"][0];
    assert_eq!(named(u1, &expected), expected);
    assert_eq!(
        u1["building_link_evidence"]["building_link_reason"],
        Value::Null
    );
    let expected = json!({"register_pk": "u2", "ho_name": "102호", "floor_label": "1층", "exclusive_area_m2": null,
        "official_price_history": []});
    assert_eq!(named(&t1["units"][1], &expected), expected);

    let third = &built[&place(3)];
    assert_eq!(third.0, "[]");
    let unlinked: Value = serde_json::from_str(&third.1)?;
    assert_eq!(unlinked.as_array().map(Vec::len), Some(1));
    let expected = json!({"register_pk": "u3", "ho_name": "", "floor_label": "", "building_id": null,
        "building_register_pk": null, "parcel_id": place(3)});
    assert_eq!(named(&unlinked[0], &expected), expected);
    assert_eq!(
        unlinked[0]["building_link_evidence"]["building_link_reason"],
        "unverified_building_link_evidence"
    );
    Ok(())
}

/// A building is called what the register calls it, and never by a person's name.
#[test]
fn a_building_is_called_by_its_own_name_and_never_by_a_person_s() -> anyhow::Result<()> {
    for (written, shown) in [
        (" 창고동 ", Some("창고동")),
        ("전기실", Some("전기실")),
        ("에이비씨 제2공장", Some("에이비씨 제2공장")),
        // Of the shape of a name, but a number stands before it, or more is said after the 동.
        ("2차나동", Some("2차나동")),
        ("오합동 제2창고", Some("오합동 제2창고")),
        ("", None),
        ("홍길순", None),
        ("남궁길순", None),
        ("홍길순동", None),
        ("가동(홍길순주택)", None),
        ("홍길순씨 축사", None),
        ("홍길순씨동물관련시설", None),
        // 「주님」 ends a name, and is a church's word.
        ("홍길주님 축사", None),
        ("우리주님의교회", Some("우리주님의교회")),
    ] {
        let change = format!(
            "{SPELLED} UPDATE silver_building_register_title SET dong_name_raw = '{written}';"
        );
        let built = documents(folder()?, &[], &change)?;
        let building: Value = serde_json::from_str::<Value>(&built[&place(1)].0)?[0].take();
        assert_eq!(building["dong_name"], json!(shown), "{written}");
    }
    Ok(())
}

/// A building says the day it was approved only when the register wrote a whole one.
#[test]
fn a_building_says_its_approval_day_only_when_the_register_wrote_one() -> anyhow::Result<()> {
    for (written, day) in [
        ("'19990630', approval_year = 1999", Some("1999-06-30")),
        ("'1999', approval_year = 1999", None),
        ("'19990600', approval_year = 1999", None),
        ("'19990231', approval_year = 1999", None),
        ("'99999999', approval_year = NULL", None),
        ("NULL, approval_year = NULL", None),
    ] {
        let change = format!(
            "{SPELLED} UPDATE silver_building_register_title SET approval_date_raw = {written};"
        );
        let built = documents(folder()?, &[], &change)?;
        let building: Value = serde_json::from_str::<Value>(&built[&place(1)].0)?[0].take();
        assert_eq!(building["approval_date"], json!(day), "{written}");
    }
    Ok(())
}

/// A floor area is over 100,000 m² a floor only on a footprint a tenth of it: else its decimal point was lost.
#[test]
fn a_building_says_a_floor_area_its_floors_and_footprint_hold() -> anyhow::Result<()> {
    for (written, area) in [
        ("200000, NULL, 1, 1", json!(200_000.0)),
        ("200000.5, NULL, 1, 1", Value::Null),
        ("200000.5, 10000.1, 1, 1", json!(200_000.5)),
        ("200000.5, 9999.9, 1, 1", Value::Null),
        ("100000.5, 0, 0, NULL", Value::Null),
        ("0, 100, 1, 1", Value::Null),
    ] {
        let change = format!(
            "{SPELLED} UPDATE silver_building_register_title \
             SET (floor_area_m2, building_area_m2, ground_floor_count, basement_floor_count) = ({written});"
        );
        let built = documents(folder()?, &[], &change)?;
        let building: Value = serde_json::from_str::<Value>(&built[&place(1)].0)?[0].take();
        assert_eq!(building["floor_area_m2"], area, "{written}");
    }
    Ok(())
}

/// The register writes 0 where it states nothing, so a 0 is no number of elevators; nor is what the building's two floors
/// have no room for its height or its elevators.
#[test]
fn a_building_says_a_height_and_elevators_its_floors_have_room_for() -> anyhow::Result<()> {
    for (written, height, passenger, emergency) in [
        ("120.5, 12.5, 2, 1", json!(12.5), json!(2), json!(1)),
        ("120.5, 0.5, 0, 0", Value::Null, Value::Null, Value::Null),
        ("120.5, 35.5, 3, 3", json!(35.5), json!(3), json!(3)),
        ("120.5, 35.6, 4, 4", Value::Null, Value::Null, Value::Null),
        ("NULL, 20, 1, 2", json!(20.0), json!(1), Value::Null),
        ("NULL, 20.5, 2, 1", Value::Null, Value::Null, json!(1)),
        (
            "120.5, NULL, NULL, NULL",
            Value::Null,
            Value::Null,
            Value::Null,
        ),
    ] {
        let change = format!(
            "{SPELLED} UPDATE silver_building_register_title \
             SET (floor_area_m2, height_m, passenger_elevator_count, emergency_elevator_count) = ({written});"
        );
        let built = documents(folder()?, &[], &change)?;
        let building: Value = serde_json::from_str::<Value>(&built[&place(1)].0)?[0].take();
        let expected = json!({"height_m": height, "passenger_elevator_count": passenger,
            "emergency_elevator_count": emergency});
        assert_eq!(named(&building, &expected), expected, "{written}");
    }
    Ok(())
}

/// A building's kind, then the floor area, spaces, coverage and ratio its card says.
type Card<'a> = (&'a str, &'a str);

/// What the first parcel's document says of its site after `change`; of each 총괄표제부 the same numbers in text.
fn site(buildings: &[Card<'_>], cards: &[&str], change: &str) -> anyhow::Result<Value> {
    let buildings = buildings.iter().enumerate().map(|(at, (kind, said))| {
        format!(
            "INSERT INTO silver_building_register_title (mgm_bldrgst_pk, pnu, main_or_annex_kind, floor_area_m2, \
               indoor_self_parking_count, building_coverage_ratio, floor_area_ratio) \
             VALUES ('b{at}', '9999910100100010000', '{kind}', {said});"
        )
    });
    let cards = cards.iter().enumerate().map(|(at, said)| {
        format!(
            "INSERT INTO silver_building_register_master (mgmt_key, pnu, total_floor_area_m2, parking_count, \
               building_coverage_ratio, floor_area_ratio) VALUES ('s{at}', ' 9999910100100010000', {said});"
        )
    });
    let rows = buildings.chain(cards).collect::<Vec<_>>().concat();
    let connection = open_engine(None, None)?;
    let change = format!("{SPELLED} DELETE FROM silver_building_register_title; {rows} {change}");
    setup(&connection, &[], &change)?;
    read_for_test(folder()?, &connection, EDITION, "")?;
    build(folder()?, &connection, true)?;
    let said: Option<Option<String>> = connection
        .prepare("SELECT site_json FROM built WHERE place_id = ?")?
        .query_map([place(1)], |row| row.get(0))?
        .next()
        .transpose()?;
    let Some(said) = said.flatten() else {
        return Ok(Value::Null);
    };
    let said: Value = serde_json::from_str(&said)?;
    Ok(json!([
        said["floor_area_m2"],
        said["parking_count"],
        said["building_coverage_ratio"],
        said["floor_area_ratio"]
    ]))
}

/// A parcel with no 총괄표제부 is said by the cards of its 주건축물s, whose floor areas count their annexes in. Spaces and
/// ratios are one card's word or nobody's.
#[test]
fn a_site_with_no_card_is_said_by_its_main_buildings() -> anyhow::Result<()> {
    let cases: [(&str, &[Card<'_>], Value); 8] = [
        (
            "one main building, whose card is the whole site's",
            &[("main", "120.5, 7, 55.5, 80")],
            json!([120.5, 7, 55.5, 80.0]),
        ),
        (
            "its annex is not added",
            &[
                ("main", "120.5, 7, 55.5, 80"),
                ("annex", "20.5, 7, 55.5, 80"),
            ],
            json!([120.5, 7, 55.5, 80.0]),
        ),
        (
            "several main buildings: their areas add up, and whose the rest is is not known",
            &[
                ("main", "100, 7, 55.5, 80"),
                ("unknown", "50.25, 7, 55.5, 80"),
                ("annex", "9, 0, NULL, NULL"),
            ],
            json!([150.25, null, null, null]),
        ),
        (
            "one of them states no area",
            &[
                ("main", "100, NULL, NULL, NULL"),
                ("main", "NULL, NULL, NULL, NULL"),
            ],
            json!([null, null, null, null]),
        ),
        (
            "one of them states an area it cannot have",
            &[
                ("main", "100, 7, 55.5, 80"),
                ("main", "100000.5, 7, 55.5, 80"),
            ],
            json!([null, null, null, null]),
        ),
        (
            "ratios no site has",
            &[("main", "100, 0, 100.5, 1500.5")],
            json!([100.0, null, null, null]),
        ),
        (
            "ratios that read as 0",
            &[("main", "100, 0, 0.009, 0.009")],
            json!([100.0, null, null, null]),
        ),
        (
            "an annex whose main building stands on another parcel",
            &[("annex", "20.5, 7, 55.5, 80")],
            Value::Null,
        ),
    ];
    for (case, buildings, expected) in cases {
        assert_eq!(site(buildings, &[], "")?, expected, "{case}");
    }
    Ok(())
}

#[test]
fn a_site_is_said_by_its_own_card_first() -> anyhow::Result<()> {
    let one: &[Card<'_>] = &[("main", "100, 7, 55.5, 80")];
    let card = "'170.5', '12', '40.2', '90.1'";
    let cases: [(&str, &[Card<'_>], &[&str], Value); 7] = [
        (
            "the site's card says it for all of them",
            &[("main", "100, 7, 55.5, 80"), ("main", "50, 7, 55.5, 80")],
            &[card],
            json!([170.5, 12, 40.2, 90.1]),
        ),
        (
            "even one whose own card states an area it cannot have",
            &[("main", "100000.5, 7, 55.5, 80")],
            &[card],
            json!([170.5, 12, 40.2, 90.1]),
        ),
        (
            "a card that states such an area: what the buildings add up to is no site's",
            one,
            &["'100000.5', '12', '40.2', '90.1'"],
            json!([null, 12, 40.2, 90.1]),
        ),
        (
            "a card that wrote 0: the area is still the buildings', the rest is the site's to say",
            one,
            &["'0', '0', '0', '0'"],
            json!([100.0, null, null, null]),
        ),
        (
            "nor did it write anything",
            one,
            &["'', NULL, '', NULL"],
            json!([100.0, null, null, null]),
        ),
        (
            "two cards of one site, alike: both areas count",
            one,
            &[card, card],
            json!([341.0, null, null, null]),
        ),
        // No building at all, so a document with no site: the parcel has none.
        ("no building", &[], &[card], Value::Null),
    ];
    for (case, buildings, cards, expected) in cases {
        assert_eq!(site(buildings, cards, "")?, expected, "{case}");
    }
    Ok(())
}

/// A site's floor area is held to the footprint its card states, or to its main buildings' together when it states none.
#[test]
fn a_site_says_a_floor_area_its_footprint_holds() -> anyhow::Result<()> {
    let buildings: &[Card<'_>] = &[("main", "100, 7, 55.5, 80"), ("main", "50, 7, 55.5, 80")];
    for (stated, theirs, area) in [
        ("'50000.1'", "NULL", json!(1_000_001.0)),
        ("'49999.9'", "90000", Value::Null),
        ("'0'", "25000.1", json!(1_000_001.0)),
        ("NULL", "24999.9", Value::Null),
    ] {
        let footprints = format!(
            "UPDATE silver_building_register_master SET building_area_m2 = {stated}; \
             UPDATE silver_building_register_title SET building_area_m2 = {theirs}, ground_floor_count = 2;"
        );
        let said = site(buildings, &["'1000001', '12', '40.2', '90.1'"], &footprints)?;
        assert_eq!(said[0], area, "{stated} {theirs}");
    }
    Ok(())
}

/// The areas of a parcel's buildings do not add up to its site's: which of them are annexes is said.
#[test]
fn a_building_says_whether_it_is_an_annex() -> anyhow::Result<()> {
    for (kind, annex) in [
        ("'annex'", true),
        ("'main'", false),
        ("'unknown'", false),
        ("NULL", false),
    ] {
        let change = format!(
            "{SPELLED} UPDATE silver_building_register_title SET main_or_annex_kind = {kind};"
        );
        let built = documents(folder()?, &[], &change)?;
        let building: Value = serde_json::from_str::<Value>(&built[&place(1)].0)?[0].take();
        assert_eq!(building["is_annex"], json!(annex), "{kind}");
    }
    Ok(())
}

/// A run says how many rows of each register column it was given empty.
#[test]
fn the_rows_that_name_a_person_are_counted() -> anyhow::Result<()> {
    let connection = open_engine(None, None)?;
    let change =
        format!("{SPELLED} UPDATE silver_building_register_title SET dong_name_raw = '홍길순';");
    setup(&connection, &[], &change)?;
    read_for_test(folder()?, &connection, EDITION, "")?;
    assert_eq!(
        json!(folder()?.emptied(&connection, &Source::Local)?),
        json!({"silver.building_register_title.dong_name_raw": 2})
    );
    Ok(())
}

/// A factory's, warehouse's or shop's facilities: 0 and a number no facility has are null, a volume written in the persons
/// column is a volume, a row that states nothing is not listed, a row the source
/// repeats whole is one facility and two rows alike in what is shown are two, and the largest comes first.
#[test]
fn a_building_lists_its_sewage_facilities_largest_first() -> anyhow::Result<()> {
    for (purpose, shown) in [
        ("공장", true),
        ("제2종근린생활시설", true),
        ("단독주택", false),
    ] {
        let change = format!(
            "{SPELLED} UPDATE silver_building_register_title SET purpose_name_raw = '{purpose}'; \
             DELETE FROM silver_building_register_sewage_facility; \
             INSERT INTO silver_building_register_sewage_facility BY NAME SELECT * FROM (VALUES \
               ('t1', '하수종말처리장연결', NULL, '0', '0', 'h1'), ('t1', NULL, NULL, '0', NULL, 'h2'), \
               ('t1', '부패탱크방법', NULL, '20', '3.5', 'h3'), ('t1', NULL, NULL, '20', '10', 'h4'), \
               ('t1', '접촉폭기방법', '루베', '60', '0', 'h5'), ('t1', '폭기방법', '인용', '20001', '10001', 'h6'), \
               ('t1', NULL, NULL, '20001', NULL, 'h7'), ('gone', '폭기방법', NULL, '5', NULL, 'h8'), \
               ('t1', '부패탱크방법', NULL, '20', '3.5', 'h3'), ('t1', NULL, NULL, '20', '10', 'h9')) \
               v(mgm_bldrgst_pk, mode_cd_nm, unit_gb_cd_nm, capa_psper, capa_lube, mgmt_key);"
        );
        let built = documents(folder()?, &[], &change)?;
        let buildings: Value = serde_json::from_str(&built[&place(1)].0)?;
        let listed = [
            (Value::Null, json!(20.0), json!(10.0)),
            (Value::Null, json!(20.0), json!(10.0)),
            (json!("부패탱크방법"), json!(20.0), json!(3.5)),
            (json!("접촉폭기방법"), Value::Null, json!(60.0)),
            (json!("하수종말처리장연결"), Value::Null, Value::Null),
            (json!("폭기방법"), Value::Null, Value::Null),
        ]
        .map(|(name, persons, volume)| {
            json!({"method_name": name, "capacity_persons": persons, "capacity_m3": volume})
        });
        let expected = if shown { json!(listed) } else { json!([]) };
        assert_eq!(buildings[0]["sewage_facilities"], expected, "{purpose}");
    }
    Ok(())
}

/// One register row moves, or a number: the places a partial run names get the documents a whole run would give them, and
/// no other place's document would differ.
#[test]
fn a_partial_run_builds_what_a_whole_one_would() -> anyhow::Result<()> {
    let before = documents(folder()?, &[], "")?;
    // The registers more than one step reads are read once, when the run reads those steps.
    for (moved, change, once) in [
        (TITLES, "UPDATE silver_building_register_title SET pnu = '9999910100100080000' WHERE mgm_bldrgst_pk = 't3';", true),
        (SITES, "UPDATE silver_building_register_master SET total_floor_area_m2 = '77.5' WHERE mgmt_key IN ('s0', 's1', 's2');", false),
        (UNITS, "UPDATE silver_building_register_unit SET building_link_reason = 'refused' WHERE mgm_bldrgst_pk IN ('u3', 'u45', 'u87');", true),
        (UNITS, "DELETE FROM silver_building_register_unit WHERE mgm_bldrgst_pk IN ('u4', 'u46');", true),
        (AREAS, "UPDATE silver_building_register_unit_area SET area_m2 = 77.5 WHERE area_row_id IN ('a5', 'a6', 'a7', 'a8');", true),
        (FLOORS, "UPDATE silver_building_register_floor SET floor_display_ko = '새 층' WHERE floor_row_id IN ('f5', 'f6');", false),
        (SEWAGE, "UPDATE silver_building_register_sewage_facility SET capa_psper = '7' WHERE mgmt_key IN ('h107', 'h129');", false),
        (PRICES, "UPDATE silver_unit_official_price SET price_won = 999 WHERE mgm_bldrgst_pk IN ('u5', 'u6', 'u7');", false),
        // A parcel under a new number, then a number no place holds any more, which units of other parcels' buildings name.
        (NUMBERS, "UPDATE gold_place_id_registry SET current_code = '9999910100100980000' WHERE current_code = '9999910100100020000'; \
            INSERT INTO gold_place_number SELECT * REPLACE ('9999910100100980000' AS pnu) FROM gold_place_number \
              WHERE pnu = '9999910100100020000';", true),
        (NUMBERS, "DELETE FROM gold_place_number WHERE pnu = '9999910900100070000';", true),
    ] {
        let whole = documents(folder()?, &[], change)?;
        let connection = open_engine(None, None)?;
        let (base, _) = partial_for_test(
            folder()?,
            &connection,
            EDITION,
            &[moved],
            &|| setup(&connection, &[], ""),
            &|| setup(&connection, &[], change),
        )?;
        assert_eq!(base.read_millis.contains_key(TITLES), once, "{change}");
        let named: BTreeSet<String> = connection
            .prepare("SELECT place_id FROM targets")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        assert!(!named.is_empty() && named.len() < whole.len(), "{change}: {named:?}");
        let of_named: Rows = whole
            .iter()
            .filter(|(place, _)| named.contains(*place))
            .map(|(place, row)| (place.clone(), row.clone()))
            .collect();
        assert!(build(folder()?, &connection, false)? == of_named, "{change}");
        for (place, row) in &whole {
            assert!(named.contains(place) || before.get(place) == Some(row), "{change}: {place}");
        }
    }
    Ok(())
}

/// The registers still name the number a parcel stood under before, or the lot under a code its 동 had before any the
/// registry knows: its buildings, units and prices are its place's, under the number it shows now.
#[test]
fn a_parcel_s_buildings_follow_it_to_its_new_number() -> anyhow::Result<()> {
    let now = parcel(1);
    let built = documents(folder()?, &[], "")?;
    assert_eq!(built[&place(1)].2, now);
    for (written, held, codes) in [
        (BEFORE, &[BEFORE][..], String::new()),
        (
            "9999920200100010000",
            &[][..],
            test_codes(&[("9999910100", &["9999920200"])]),
        ),
    ] {
        let change = format!(
            "{codes} UPDATE silver_building_register_title SET pnu = '{written}' WHERE pnu = '{now}'; \
             UPDATE silver_building_register_unit SET pnu = '{written}' WHERE pnu = '{now}';"
        );
        assert_eq!(documents(folder()?, held, &change)?, built, "{written}");
    }
    Ok(())
}

/// A building and an unlinked unit on it are in no document, and a unit its building claims is there as one of the
/// building's own parcel.
#[test]
fn a_number_no_place_holds_is_in_no_document() -> anyhow::Result<()> {
    let change = format!(
        "{SPELLED} UPDATE silver_building_register_title SET pnu = '{BEFORE}' WHERE mgm_bldrgst_pk = 't2'; \
         UPDATE silver_building_register_unit SET pnu = '{BEFORE}' WHERE mgm_bldrgst_pk IN ('u1', 'u3');"
    );
    let built = documents(folder()?, &[], &change)?;
    assert_eq!(
        built.keys().cloned().collect::<Vec<_>>(),
        [place(1), place(2)]
    );
    assert!(built.values().all(|row| row.1 == "[]"));
    let buildings: Value = serde_json::from_str(&built[&place(1)].0)?;
    assert_eq!(buildings.as_array().map(Vec::len), Some(1));
    let units = &buildings[0]["units"];
    assert_eq!(
        [0, 1].map(|at| json!([units[at]["register_pk"], units[at]["parcel_id"]])),
        [json!(["u1", place(1)]), json!(["u2", place(2)])]
    );
    Ok(())
}

/// A register row that cannot be right stops the build, and the message names what is wrong.
#[test]
fn a_wrong_register_row_stops_the_build() -> anyhow::Result<()> {
    for (change, said) in [
        ("UPDATE silver_building_register_unit_area SET area_m2 = -1;", "면적: 0보다"),
        ("INSERT INTO silver_building_register_unit_area SELECT * FROM silver_building_register_unit_area;", "면적: 줄 번호"),
        ("UPDATE silver_building_register_title SET floor_area_m2 = -1;", "연면적"),
        ("UPDATE silver_building_register_title SET ground_floor_count = -1;", "지상 층수"),
        ("UPDATE silver_building_register_title SET basement_floor_count = 40000;", "지하 층수"),
        // The second row stands on another parcel, where no document would show it beside the first.
        ("INSERT INTO silver_building_register_title SELECT * REPLACE ('9999910100100080000' AS pnu) \
            FROM silver_building_register_title WHERE pnu = '9999910100100010000';", "표제부: 등록부 열쇠"),
        // Its areas count twice too, and either check may speak first.
        ("INSERT INTO silver_building_register_unit SELECT * REPLACE ('9999910100100080000' AS pnu) \
            FROM silver_building_register_unit WHERE pnu = '9999910100100010000';", "겹친다"),
        ("UPDATE silver_building_register_title SET pnu = '99999' WHERE pnu = '9999910100100010000';", "표제부: 필지 번호"),
        ("UPDATE silver_building_register_unit SET pnu = '99999' WHERE pnu = '9999910100100010000';", "전유부: 필지 번호"),
        ("INSERT INTO silver_building_register_floor SELECT * REPLACE ('다른 층' AS floor_display_ko) \
            FROM silver_building_register_floor;", "층: 줄 번호"),
        ("INSERT INTO silver_unit_official_price SELECT * REPLACE (price_won + 1 AS price_won) \
            FROM silver_unit_official_price;", "tie on their version order"),
        ("UPDATE silver_unit_official_price SET base_date = base_date || '0';", "공시가격"),
    ] {
        let refused = documents(folder()?, &[], change).err().map(|error| format!("{error:?}"));
        assert!(refused.as_ref().is_some_and(|text| text.contains(said)), "{change}: {refused:?}");
    }
    Ok(())
}
