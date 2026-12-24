//! The building folder on synthetic registers (PNUs under `99999`): every document is the one the lane's stage builds of
//! the same inputs, a partial run builds what a whole one would, and a parcel's buildings follow it to its new number.
//!
//! The rows are picks of [`ROWS`]'s lists, so links with evidence, without it, refused and approved all occur.

use std::collections::{BTreeMap, BTreeSet};

use duckdb::Connection;

use crate::{
    building_profile_stage::BUILDING_PROFILE,
    dataset_stage::{contract, DatasetStage},
    duckdb_parquet_stage::{duckdb_type, open_engine},
    kind_versions_stage::{partial_for_test, read_for_test, KindVersionsStage},
};

pub(super) const EDITION: &str = "synthetic__parcel-209906";
pub(super) const TITLES: &str = "silver.building_register_title";
pub(super) const UNITS: &str = "silver.building_register_unit";
const FLOORS: &str = "silver.building_register_floor";
const AREAS: &str = "silver.building_register_unit_area";
pub(super) const PRICES: &str = "silver.unit_official_price";
/// The number the first parcel stood under before, in the test that gives it one.
pub(super) const BEFORE: &str = "9999910100100990000";

pub(super) fn parcel(lot: u32) -> String {
    format!("999991010010{lot:03}0000")
}

const ROWS: &str = "\
CREATE OR REPLACE TEMP MACRO pick(seed, choices) AS choices[1 + CAST(hash(seed) % len(choices) AS BIGINT)]; \
INSERT INTO silver_building_register_title BY NAME SELECT 't' || i AS mgm_bldrgst_pk, \
  pick('t1' || i, [@parcels@, NULL, ' 9999910100100020000 ', '9999910900100030000']) AS pnu, \
  pick('t2' || i, [' 02000 ', '', NULL, '01000']) AS purpose_code_raw, \
  pick('t3' || i, ['공동주택', NULL]) AS purpose_name_raw, pick('t4' || i, ['11', NULL]) AS structure_code_raw, \
  pick('t5' || i, ['철근', '']) AS structure_name_raw, pick('t6' || i, [0.0, 120.5, NULL, 33.25]) AS floor_area_m2, \
  pick('t7' || i, [5, NULL, 2]) AS ground_floor_count, pick('t8' || i, [NULL, 1]) AS basement_floor_count, \
  pick('t9' || i, [1999, NULL]) AS approval_year FROM range(40) rows(i); \
INSERT INTO silver_building_register_floor BY NAME SELECT 't' || (i % 44) AS mgm_bldrgst_pk, \
  'f' || i AS floor_row_id, pick('f1' || i, ['ground', 'basement', 'rooftop', NULL]) AS floor_kind, \
  pick('f2' || i, [1, 2, NULL]) AS floor_number, i % 5 AS floor_index, \
  pick('f3' || i, ['1층', NULL]) AS floor_display_ko FROM range(150) rows(i); \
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

/// The inputs, then `change`; each `(place, code, until)` of `lines` a number of a place.
pub(super) fn setup(
    connection: &Connection,
    lines: &[(&str, &str, bool)],
    change: &str,
) -> anyhow::Result<()> {
    let parcels: Vec<String> = (1..=8).map(parcel).collect();
    let standing: Vec<&str> = parcels.iter().map(String::as_str).collect();
    let open = parcels
        .iter()
        .map(|pnu| (pnu.as_str(), pnu.as_str(), false));
    let numbers = open
        .chain(lines.iter().copied())
        .map(|(place, code, closed)| {
            let until = if closed { "'2099-01-01'" } else { "NULL" };
            format!(
                "('parcel', '99', 'place-{place}', '{code}', '2098-01-01', {until}, 'synthetic-release', \
                 TIMESTAMP '2099-01-01')"
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut tables = String::new();
    for table in [TITLES, UNITS, FLOORS, AREAS, PRICES] {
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
        "{places} {bridge} INSERT INTO gold_place_id_bridge VALUES {numbers}; \
         ALTER TABLE gold_place_id_bridge ADD COLUMN version_seq BIGINT DEFAULT 1; \
         CREATE OR REPLACE TABLE silver_legal_dong_code_change (kind VARCHAR, old_code VARCHAR, \
           new_code VARCHAR, level VARCHAR, effective_date VARCHAR, source VARCHAR); \
         INSERT INTO silver_legal_dong_code_change VALUES \
           ('pair', '9999910900', '9999910100', 'eupmyeondong', '2099-01-01', 'official:x'); \
         {tables} {rows} {change}",
        places = crate::place_id_join::test_places(&standing, &[]),
        bridge = crate::place_id_join::TEST_BRIDGE,
        rows = ROWS
            .replace("@parcels@", &listed)
            .replace("@application@", APPLICATION),
    ))?)
}

fn folder() -> anyhow::Result<&'static DatasetStage> {
    crate::dataset_folders::stage("by-pnu/building-profile")
}

/// Each built parcel's documents, place and digest.
type Rows = BTreeMap<String, (String, String, Option<String>, String)>;

fn built(connection: &Connection) -> anyhow::Result<Rows> {
    Ok(connection
        .prepare(
            "SELECT pnu, buildings_json, unlinked_units_json, place_id, row_digest FROM built",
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
fn documents(
    stage: &dyn KindVersionsStage,
    lines: &[(&str, &str, bool)],
    change: &str,
) -> anyhow::Result<Rows> {
    let connection = open_engine(None, None)?;
    setup(&connection, lines, change)?;
    read_for_test(stage, &connection, EDITION, "")?;
    let rows = build(stage, &connection, true)?;
    crate::kind_versions_stage::ensure_no_commit_tables(&connection)?;
    Ok(rows)
}

#[test]
fn a_folder_s_documents_are_the_stage_s() -> anyhow::Result<()> {
    let of_folder = documents(folder()?, &[], "")?;
    assert_eq!(of_folder.len(), 8);
    assert!(of_folder == documents(&BUILDING_PROFILE, &[], "")?);
    // Every way a unit is placed occurs: under a building by its source row and by an approval, and under none.
    let all = |of: fn(&(String, String, Option<String>, String)) -> &String| {
        of_folder.values().map(of).cloned().collect::<String>()
    };
    let (linked, unlinked) = (all(|row| &row.0), all(|row| &row.1));
    assert!(
        linked.contains(APPLICATION) && linked.contains(r#""normalization_application_id":null"#)
    );
    for reason in ["refused", "unverified_building_link_evidence"] {
        assert!(
            unlinked.contains(reason) && !linked.contains(reason),
            "{reason}"
        );
    }
    Ok(())
}

/// One register row moves: the parcels a partial run names get the documents a whole run would give them, and no other
/// parcel's document would differ.
#[test]
fn a_partial_run_builds_what_a_whole_one_would() -> anyhow::Result<()> {
    let before = documents(folder()?, &[], "")?;
    // The registers more than one step reads are read once, when the run reads those steps.
    for (moved, change, once) in [
        (TITLES, "UPDATE silver_building_register_title SET pnu = '9999910100100080000' WHERE mgm_bldrgst_pk = 't3';", true),
        (UNITS, "UPDATE silver_building_register_unit SET building_link_reason = 'refused' WHERE mgm_bldrgst_pk IN ('u3', 'u45', 'u87');", true),
        (UNITS, "DELETE FROM silver_building_register_unit WHERE mgm_bldrgst_pk IN ('u4', 'u46');", true),
        (AREAS, "UPDATE silver_building_register_unit_area SET area_m2 = 77.5 WHERE area_row_id IN ('a5', 'a6', 'a7', 'a8');", true),
        (FLOORS, "UPDATE silver_building_register_floor SET floor_display_ko = '새 층' WHERE floor_row_id IN ('f5', 'f6');", false),
        (PRICES, "UPDATE silver_unit_official_price SET price_won = 999 WHERE mgm_bldrgst_pk IN ('u5', 'u6', 'u7');", false),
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
            .prepare("SELECT pnu FROM targets")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        assert!(!named.is_empty() && named.len() < whole.len(), "{change}: {named:?}");
        let of_named: Rows = whole
            .iter()
            .filter(|(pnu, _)| named.contains(*pnu))
            .map(|(pnu, row)| (pnu.clone(), row.clone()))
            .collect();
        assert!(build(folder()?, &connection, false)? == of_named, "{change}");
        for (pnu, row) in &whole {
            assert!(named.contains(pnu) || before.get(pnu) == Some(row), "{change}: {pnu}");
        }
    }
    Ok(())
}

/// The registers still name the number a parcel stood under before: its buildings, units and prices are in the document of
/// the number it stands under now, which every id in it is of.
#[test]
fn a_parcel_s_buildings_follow_it_to_its_new_number() -> anyhow::Result<()> {
    let now = parcel(1);
    let change = format!(
        "UPDATE silver_building_register_title SET pnu = '{BEFORE}' WHERE pnu = '{now}'; \
         UPDATE silver_building_register_unit SET pnu = '{BEFORE}' WHERE pnu = '{now}';"
    );
    let moved = documents(folder()?, &[(&now, BEFORE, true)], &change)?;
    assert!(moved == documents(folder()?, &[], "")?);
    Ok(())
}

/// A register row that cannot be right stops the build, in the folder as in the stage, and the message names what is wrong.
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
            FROM silver_unit_official_price;", "공시가격"),
        ("UPDATE silver_unit_official_price SET base_date = '2099-01';", "공시가격"),
    ] {
        let refused = documents(folder()?, &[], change).err().map(|error| format!("{error:?}"));
        assert!(refused.as_ref().is_some_and(|text| text.contains(said)), "{change}: {refused:?}");
        assert!(documents(&BUILDING_PROFILE, &[], change).is_err(), "{change}");
    }
    Ok(())
}
