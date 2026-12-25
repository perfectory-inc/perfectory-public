//! The building profile's SQL from read rows to documents, on synthetic registers (99999).

use serde_json::{json, Value};

use super::*;

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
/// The title's parcel, a second parcel a linked unit lies on, and a parcel of an unlinked unit.
const P1: &str = "9999910100100010000";
const P2: &str = "9999910100100020000";
// Of another 법정동 than P1 and P2, so a 시군구 can be cut between them.
const P3: &str = "9999910200100030000";

/// The read tables as `spool` leaves them, then the queries it spools, as the loaded 시도.
fn staged() -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(&format!(
        "CREATE TABLE profile_title_rows (mgm_bldrgst_pk VARCHAR, pnu VARCHAR, purpose_code_raw VARCHAR, \
           purpose_name_raw VARCHAR, structure_code_raw VARCHAR, structure_name_raw VARCHAR, \
           floor_area_m2 DOUBLE, ground_floor_count INTEGER, basement_floor_count INTEGER, approval_year INTEGER); \
         INSERT INTO profile_title_rows VALUES \
           ('t2', '{P1}', ' 02000 ', '공동주택', '11', '철근콘크리트구조', 0.0, 5, NULL, 2001), \
           ('t1', '{P1}', '', NULL, NULL, NULL, 120.5, 2, 1, 1999); \
         CREATE TABLE profile_unit_rows (mgm_bldrgst_pk VARCHAR, pnu VARCHAR, building_mgm_bldrgst_pk VARCHAR, \
           dong_join_name VARCHAR, dong_name_raw VARCHAR, unit_label_ko VARCHAR, unit_name_raw VARCHAR, \
           floor_number INTEGER, floor_kind VARCHAR, unit_row_id VARCHAR, building_link_method VARCHAR, \
           building_link_source_record_id VARCHAR, building_link_input_sha256 VARCHAR, \
           building_link_reason VARCHAR, normalization_application_id VARCHAR); \
         INSERT INTO profile_unit_rows VALUES \
           ('u2', '{P2}', 't1', '가동', '가동', '102호', NULL, 1, 'ground', 'r2', 'parent_key', 'rec', '{SHA}', NULL, NULL), \
           ('u1', '{P2}', 't1', '가동', '가동', NULL, '101', 2, 'basement', 'r1', 'parent_key', 'rec', '{SHA}', NULL, NULL), \
           ('u3', '{P3}', 't1', NULL, NULL, NULL, NULL, NULL, NULL, 'r3', 'parent_key', 'rec', 'short', NULL, NULL); \
         CREATE TABLE profile_floor_rows (mgm_bldrgst_pk VARCHAR, floor_row_id VARCHAR, floor_kind VARCHAR, \
           floor_number INTEGER, floor_index INTEGER, floor_display_ko VARCHAR); \
         INSERT INTO profile_floor_rows VALUES \
           ('t1', 'f2', 'rooftop', 1, 3, '옥탑1층'), ('t1', 'f1', 'ground', 1, 1, '1층'), \
           ('gone', 'f9', 'ground', 1, 1, '1층'); \
         CREATE TABLE profile_area_rows (mgm_bldrgst_pk VARCHAR, area_row_id VARCHAR, area_kind VARCHAR, \
           area_m2 DOUBLE, usage_name_raw VARCHAR, structure_name_raw VARCHAR, floor_kind VARCHAR); \
         INSERT INTO profile_area_rows VALUES \
           ('u1', 'a1', 'exclusive', 30.25, '주거', '철근', 'ground'), \
           ('u1', 'a2', 'exclusive', 10.5, '창고', '철골', 'ground'), \
           ('u1', 'a3', 'common', 4.0, '계단실', NULL, 'rooftop'), \
           ('t1', 'a4', 'common', 2.0, '물탱크', NULL, 'rooftop'), \
           ('u3', 'a5', 'common', 7.0, '기계실', NULL, 'rooftop'); \
         CREATE TABLE profile_price_rows (mgm_bldrgst_pk VARCHAR, base_date VARCHAR, price_won BIGINT); \
         INSERT INTO profile_price_rows VALUES ('u1', '20240101', 100), ('u1', '20250101', 120);"
    ))?;
    let [titles_sql, unit_areas_sql, roofs_sql, buildings_query, floors_query, units_query, _] =
        filled()?;
    connection.execute_batch(&titles_sql)?;
    building_unit_placement::place(
        &connection,
        "profile_unit_rows",
        "profile_titles",
        "profile_placed",
    )?;
    connection.execute_batch(&format!(
        "{unit_areas_sql}\n{roofs_sql}\n\
         CREATE TABLE {BUILDINGS} AS {buildings_query}; CREATE TABLE {FLOORS} AS {floors_query}; \
         CREATE TABLE {UNITS} AS {units_query}; CREATE TABLE {UNIT_PNUS} AS {UNIT_PNUS_QUERY}; \
         CREATE TABLE {PRICES} AS {PRICES_QUERY};"
    ))?;
    // The place ids the shared driver spools from the bridge (`place_id_join`).
    connection.execute_batch(&format!(
        "CREATE TABLE place_ids (pnu VARCHAR, place_id VARCHAR, place_unit VARCHAR, place_code_until VARCHAR); \
         INSERT INTO place_ids SELECT pnu, 'place-' || pnu, '9999900000', NULL \
           FROM (VALUES ('{P1}'), ('{P2}'), ('{P3}')) held(pnu);"
    ))?;
    BUILDING_PROFILE.create_built(&connection)?;
    build(&connection, "s1", "2026-12-10T00:00:00Z")?;
    Ok(connection)
}

fn documents(connection: &Connection) -> anyhow::Result<Vec<(String, Value, Value)>> {
    let rows: Vec<(String, String, String)> = connection
        .prepare("SELECT pnu, buildings_json, unlinked_units_json FROM built ORDER BY pnu")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    rows.into_iter()
        .map(|(pnu, buildings, unlinked)| {
            Ok((
                pnu,
                serde_json::from_str(&buildings)?,
                serde_json::from_str(&unlinked)?,
            ))
        })
        .collect()
}

/// A PNU a title or a unit names has one row; a unit whose link has evidence is nested under its
/// building on the title's PNU, one without it is served unlinked under its own PNU.
#[test]
fn every_title_and_unit_pnu_has_one_document() -> anyhow::Result<()> {
    let connection = staged()?;
    let documents = documents(&connection)?;
    let keys: Vec<&str> = documents.iter().map(|(pnu, _, _)| pnu.as_str()).collect();
    assert_eq!(keys, [P1, P2, P3]);
    let (_, buildings, unlinked) = &documents[0];
    let registers: Vec<&str> = buildings
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b["register_pk"].as_str())
        .collect();
    assert_eq!(registers, ["t1", "t2"], "the titles in register key order");
    assert_eq!(unlinked, &json!([]));
    // P2 holds only units hung off P1's building: a row with no building and no unlinked unit.
    assert_eq!(documents[1].1, json!([]));
    assert_eq!(documents[1].2, json!([]));
    let unlinked: Vec<&str> = documents[2]
        .2
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| u["register_pk"].as_str())
        .collect();
    assert_eq!(unlinked, ["u3"]);
    Ok(())
}

/// A title's fields as the Spark job writes them: its codes trimmed (an empty one null), a floor
/// area that is not positive null, the basement count 0 when absent, its floors in floor row id
/// order, its rooftop from its floors and the rooftop areas of its own and its linked units.
#[test]
fn a_title_carries_its_floors_and_its_rooftop() -> anyhow::Result<()> {
    let connection = staged()?;
    let documents = documents(&connection)?;
    let buildings = &documents[0].1;
    let t1 = &buildings[0];
    let t2 = &buildings[1];
    assert_eq!(t1["purpose_code"], Value::Null);
    assert_eq!(t2["purpose_code"], json!("02000"));
    assert_eq!(t2["purpose_name"], json!("공동주택"));
    assert_eq!(t2["floor_area_m2"], Value::Null);
    assert_eq!(t1["floor_area_m2"], json!(120.5));
    assert_eq!(t2["below_ground_floors"], json!(0));
    assert_eq!(t1["below_ground_floors"], json!(1));
    assert_eq!(t1["stories"], json!(2));
    assert_eq!(t1["built_year"], json!(1999));
    let floors: Vec<&str> = t1["floors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["floor_row_id"].as_str())
        .collect();
    assert_eq!(floors, ["f1", "f2"]);
    assert_eq!(t1["has_rooftop"], json!(true));
    assert_eq!(t2["has_rooftop"], json!(false));
    assert_eq!(t2["floors"], json!([]));
    // The title's own rooftop area and its linked unit u1's, not u3's (its link has no evidence).
    assert_eq!(t1["rooftop_area_m2"], json!(6.0));
    assert_eq!(t1["rooftop_usage"], json!("계단실 · 물탱크"));
    assert_eq!(t2["rooftop_usage"], json!(""));
    assert_eq!(t1["parcel_id"], t2["parcel_id"]);
    Ok(())
}

/// A unit's fields: 동 and 호 with their fallbacks, the floor label, the exclusive area summed and the
/// largest row's use, the price history newest first, the PNU it lies on, and the link evidence
/// with the reason an unevidenced link is given.
#[test]
fn a_unit_carries_its_area_price_and_evidence() -> anyhow::Result<()> {
    let connection = staged()?;
    let documents = documents(&connection)?;
    let units = documents[0].1[0]["units"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let names: Vec<&str> = units.iter().filter_map(|u| u["ho_name"].as_str()).collect();
    assert_eq!(names, ["101", "102호"], "ordered by 동, 호 and id");
    let u1 = &units[0];
    assert_eq!(u1["floor_label"], json!("지하 2층"));
    assert_eq!(units[1]["floor_label"], json!("1층"));
    assert_eq!(u1["exclusive_area_m2"], json!(40.75));
    assert_eq!(u1["usage_name"], json!("주거"));
    assert_eq!(u1["structure_name"], json!("철근"));
    assert_eq!(
        u1["official_price_history"],
        json!([{"base_date": "20250101", "price_won": 120}, {"base_date": "20240101", "price_won": 100}])
    );
    assert_eq!(units[1]["official_price_history"], json!([]));
    assert_eq!(u1["unit_pnu"], json!(P2));
    assert_eq!(u1["building_register_pk"], json!("t1"));
    assert_eq!(u1["building_id"], documents[0].1[0]["id"]);
    assert_eq!(
        u1["building_link_evidence"]["building_link_reason"],
        Value::Null
    );
    let u3 = &documents[2].2[0];
    assert_eq!(u3["building_id"], Value::Null);
    assert_eq!(u3["building_register_pk"], Value::Null);
    assert_eq!(u3["floor_label"], json!(""));
    assert_eq!(u3["ho_name"], json!(""));
    assert_eq!(
        u3["building_link_evidence"]["building_link_reason"],
        json!("unverified_building_link_evidence")
    );
    Ok(())
}

/// A floor of no current title is in no document, and the read counts it.
#[test]
fn a_floor_of_no_title_is_in_no_document() -> anyhow::Result<()> {
    let connection = staged()?;
    let held: i64 = connection.query_row(
        "SELECT count(*) FROM profile_floors WHERE mgm_bldrgst_pk = 'gone'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(held, 0);
    Ok(())
}

/// The stamps must be plain ids: anything else could leave the SQL.
#[test]
fn a_stamp_with_a_quote_is_refused() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    assert!(build(&connection, "s'1", "now").is_err());
    Ok(())
}

/// A 시군구 past the part's rows is cut by its 법정동 codes, and the documents stay the ones one
/// statement makes: every row a document reads lies under the document's own PNU.
#[test]
fn a_sigungu_cut_by_its_dongs_builds_the_same_documents() -> anyhow::Result<()> {
    use crate::kind_versions_parts::{build_cut, Cut};
    let connection = staged()?;
    let whole = documents(&connection)?;
    connection.execute_batch("CREATE TABLE served AS SELECT DISTINCT pnu FROM built;")?;
    BUILDING_PROFILE.create_built(&connection)?;
    let parts = build_cut(
        &BUILDING_PROFILE,
        &connection,
        true,
        "s1",
        "2026-12-10T00:00:00Z",
        &Cut { digits: 5, rows: 1 },
    )?;
    assert!(parts > 1, "{parts} part");
    assert_eq!(documents(&connection)?, whole);
    Ok(())
}

/// A unit's history is an ordered list, which does not spill: it is aggregated in the build, a
/// 시군구 at a time, and no statement of the national spool builds one (2026-12-11: the first
/// production build ran out of its 9.4 GiB three times out of three aggregating every history at once).
#[test]
fn no_national_statement_aggregates_a_price_history() -> anyhow::Result<()> {
    let [national @ .., _document] = filled()?;
    assert!(national.iter().all(|sql| !sql.contains("price_won")));
    assert!(BUILDING_PROFILE.pnu_spools().contains(&PRICES));
    Ok(())
}
