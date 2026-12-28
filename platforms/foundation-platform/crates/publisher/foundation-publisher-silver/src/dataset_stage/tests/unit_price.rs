//! The unit price folder on the building folder's synthetic registers: what a document says of its units, a partial run
//! builds what a whole one would, a parcel's prices are its place's under any number it has held, and a number no place
//! holds is in no document.

use std::collections::{BTreeMap, BTreeSet};

use duckdb::Connection;
use serde_json::{json, Value};

use super::building_profile::{
    parcel, place, setup, BEFORE, EDITION, NUMBERS, PRICES, TITLES, UNITS,
};
use crate::{
    dataset_stage::DatasetStage,
    duckdb_parquet_stage::open_engine,
    kind_versions_stage::{partial_for_test, read_for_test, KindVersionsStage},
};

/// The building of the units no evidenced link places in one, as the web's reader names it.
const UNLINKED: &str = "00000000-0000-0000-0000-000000000000";

fn folder() -> anyhow::Result<&'static DatasetStage> {
    crate::dataset_folders::stage("by-pnu/unit-price")
}

/// Each built (place, building)'s units, the number it shows and its digest.
type Rows = BTreeMap<(String, String), (String, String, String)>;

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
    let rows: Vec<_> = connection
        .prepare("SELECT place_id, building_id, units_json, pnu, row_digest FROM built")?
        .query_map([], |row| {
            Ok((
                (row.get(0)?, row.get(1)?),
                (row.get(2)?, row.get(3)?, row.get(4)?),
            ))
        })?
        .collect::<Result<_, _>>()?;
    let keyed: Rows = rows.iter().cloned().collect();
    assert_eq!(keyed.len(), rows.len(), "one row per place and building");
    Ok(keyed)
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

/// The first parcel's building has a unit of the second parcel; the second's other two units have a link without evidence
/// and none. A price of no register row, and a unit and a title of no parcel, are in no document.
const SPELLED: &str = "\
DELETE FROM silver_building_register_title; DELETE FROM silver_building_register_unit; \
DELETE FROM silver_unit_official_price; \
INSERT INTO silver_building_register_title BY NAME SELECT * FROM (VALUES \
  ('t1', ' 9999910100100010000 '), ('t9', NULL)) v(mgm_bldrgst_pk, pnu); \
INSERT INTO silver_building_register_unit BY NAME SELECT *, 'parent_key' AS building_link_method, \
  'record' AS building_link_source_record_id FROM (VALUES \
  ('u1', '9999910100100020000', 't1', 'r1', repeat('a', 64)), ('u2', '9999910100100020000', 't1', 'r2', 'short'), \
  ('u3', '9999910100100020000', NULL, 'r3', NULL), ('u4', NULL, 't1', 'r4', repeat('a', 64))) \
  v(mgm_bldrgst_pk, pnu, building_mgm_bldrgst_pk, unit_row_id, building_link_input_sha256); \
INSERT INTO silver_unit_official_price BY NAME SELECT * FROM (VALUES ('u1', '20980101', 100), \
  ('u1', '20990101', 200), ('u2', '20990101', 300), ('u3', '20990101', 400), ('u4', '20990101', 500), \
  ('u9', '20990101', 600)) v(mgm_bldrgst_pk, base_date, price_won);";

/// A document's place, whether it is of a building, its units' histories and their ids.
type Said = (String, bool, Value, Vec<String>);

/// What the documents of [`SPELLED`] say after `change`.
fn spelled(change: &str) -> anyhow::Result<Vec<Said>> {
    documents(folder()?, &[], &format!("{SPELLED} {change}"))?
        .into_iter()
        .map(|((place, building), (units, ..))| {
            let units: Vec<Value> = serde_json::from_str(&units)?;
            let ids = units
                .iter()
                .filter_map(|unit| unit["id"].as_str().map(str::to_owned))
                .collect();
            let histories = units
                .iter()
                .map(|unit| unit["official_price_history"].clone())
                .collect();
            Ok((place, building != UNLINKED, histories, ids))
        })
        .collect()
}

#[test]
fn a_document_holds_the_prices_of_its_building_s_units() -> anyhow::Result<()> {
    let built = spelled("")?;
    let [(first, true, linked, _), (second, false, unlinked, ids)] = built.as_slice() else {
        anyhow::bail!("one building's document and one of the units of none: {built:?}");
    };
    assert_eq!((first, second), (&place(1), &place(2)));
    // The newest reference date first.
    assert_eq!(
        *linked,
        json!([[{"base_date": "20990101", "price_won": 200}, {"base_date": "20980101", "price_won": 100}]])
    );
    // By the unit's id, which the test does not name: each of the two once.
    assert!(ids.len() == 2 && ids[0] < ids[1], "{ids:?}");
    let prices = [&unlinked[0][0]["price_won"], &unlinked[1][0]["price_won"]];
    assert!(prices == [300, 400] || prices == [400, 300], "{prices:?}");
    Ok(())
}

/// The digest is what a commit compares: whatever a document says moves it.
#[test]
fn every_content_column_moves_the_row_digest() -> anyhow::Result<()> {
    let digests = |change: &str| -> anyhow::Result<BTreeSet<String>> {
        Ok(documents(folder()?, &[], &format!("{SPELLED} {change}"))?
            .into_values()
            .map(|(.., digest)| digest)
            .collect())
    };
    let before = digests("")?;
    assert_eq!(before.len(), 2);
    for (change, kept) in [
        ("UPDATE silver_unit_official_price SET price_won = 201 WHERE price_won = 200;", 1),
        // Another building of the same parcel, then the same building's units on another parcel.
        ("UPDATE silver_building_register_title SET mgm_bldrgst_pk = 't2' WHERE mgm_bldrgst_pk = 't1'; \
          UPDATE silver_building_register_unit SET building_mgm_bldrgst_pk = 't2';", 1),
        ("UPDATE silver_building_register_title SET pnu = '9999910100100030000' WHERE mgm_bldrgst_pk = 't1';", 1),
        ("UPDATE gold_place_id_registry SET place_id = 'another-' || place_id; \
          UPDATE gold_place_number SET place_id = 'another-' || place_id;", 0),
    ] {
        assert_eq!(before.intersection(&digests(change)?).count(), kept, "{change}");
    }
    Ok(())
}

#[test]
fn a_partial_run_builds_what_a_whole_one_would() -> anyhow::Result<()> {
    let before = documents(folder()?, &[], "")?;
    for (moved, change) in [
        (TITLES, "UPDATE silver_building_register_title SET pnu = '9999910100100080000' WHERE mgm_bldrgst_pk = 't3';"),
        (UNITS, "UPDATE silver_building_register_unit SET building_link_reason = 'refused' WHERE mgm_bldrgst_pk = 'u12';"),
        (PRICES, "UPDATE silver_unit_official_price SET price_won = 999 WHERE mgm_bldrgst_pk IN ('u5', 'u6', 'u7');"),
        (PRICES, "DELETE FROM silver_unit_official_price WHERE mgm_bldrgst_pk IN ('u8', 'u9');"),
        // A parcel under a new number.
        (NUMBERS, "UPDATE gold_place_id_registry SET current_code = '9999910100100980000' WHERE current_code = '9999910100100020000'; \
            INSERT INTO gold_place_number SELECT * REPLACE ('9999910100100980000' AS pnu) FROM gold_place_number \
              WHERE pnu = '9999910100100020000';"),
    ] {
        let whole = documents(folder()?, &[], change)?;
        let connection = open_engine(None, None)?;
        partial_for_test(
            folder()?,
            &connection,
            EDITION,
            &[moved],
            &|| setup(&connection, &[], ""),
            &|| setup(&connection, &[], change),
        )?;
        let named: BTreeSet<String> = connection
            .prepare("SELECT place_id FROM targets")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        assert!(!named.is_empty() && named.len() < 8, "{change}: {named:?}");
        let part = |rows: &Rows, named_ones: bool| -> Rows {
            rows.iter()
                .filter(|((place, _), _)| named.contains(place) == named_ones)
                .map(|(key, row)| (key.clone(), row.clone()))
                .collect()
        };
        assert!(build(folder()?, &connection, false)? == part(&whole, true), "{change}");
        assert!(part(&before, false) == part(&whole, false), "{change}");
    }
    Ok(())
}

/// The registers still name the number a parcel stood under before: its prices are its place's, under the number it shows
/// now.
#[test]
fn a_parcel_s_prices_follow_it_to_its_new_number() -> anyhow::Result<()> {
    let now = parcel(1);
    let change = format!(
        "UPDATE silver_building_register_title SET pnu = '{BEFORE}' WHERE pnu = '{now}'; \
         UPDATE silver_building_register_unit SET pnu = '{BEFORE}' WHERE pnu = '{now}';"
    );
    let moved = documents(folder()?, &[BEFORE], &change)?;
    assert_eq!(moved, documents(folder()?, &[], "")?);
    Ok(())
}

/// A unit on it is in no document, unless a building on a parcel of ours claims it.
#[test]
fn a_number_no_place_holds_is_in_no_document() -> anyhow::Result<()> {
    let change = format!(
        "UPDATE silver_building_register_unit SET pnu = '{BEFORE}' WHERE mgm_bldrgst_pk IN ('u1', 'u2');"
    );
    let said: Vec<_> = spelled(&change)?
        .into_iter()
        .map(|(place, of_a_building, histories, _)| (place, of_a_building, histories))
        .collect();
    let prices = |rows: &[(&str, i64)]| {
        let rows = rows
            .iter()
            .map(|(date, won)| json!({"base_date": date, "price_won": won}));
        json!([rows.collect::<Vec<_>>()])
    };
    assert_eq!(
        said,
        [
            (
                place(1),
                true,
                prices(&[("20990101", 200), ("20980101", 100)])
            ),
            (place(2), false, prices(&[("20990101", 400)])),
        ]
    );
    Ok(())
}

/// A row that cannot be right stops the build, and the message names what is wrong.
#[test]
fn a_wrong_row_stops_the_build() -> anyhow::Result<()> {
    for (change, said) in [
        // The second row stands on another parcel, where no document would show it beside the first.
        ("INSERT INTO silver_building_register_title SELECT * REPLACE ('9999910100100080000' AS pnu) \
            FROM silver_building_register_title WHERE pnu = '9999910100100010000';", "표제부: 등록부 열쇠"),
        ("INSERT INTO silver_building_register_unit SELECT * REPLACE ('9999910100100080000' AS pnu) \
            FROM silver_building_register_unit WHERE pnu = '9999910100100010000';", "전유부: 등록부 열쇠"),
        ("INSERT INTO silver_building_register_title BY NAME SELECT ' ' AS mgm_bldrgst_pk, \
            '9999910100100010000' AS pnu;", "표제부: 등록부 열쇠"),
        ("UPDATE silver_building_register_title SET pnu = '99999' WHERE pnu = '9999910100100010000';", "표제부: 필지 번호"),
        ("UPDATE silver_building_register_unit SET pnu = '99999' WHERE pnu = '9999910100100010000';", "전유부: 필지 번호"),
        ("INSERT INTO silver_unit_official_price SELECT * REPLACE (price_won + 1 AS price_won) \
            FROM silver_unit_official_price;", "tie on their version order"),
        ("UPDATE silver_unit_official_price SET base_date = base_date || '0';", "공시가격"),
        ("UPDATE silver_unit_official_price SET price_won = -1;", "공시가격"),
    ] {
        let refused = documents(folder()?, &[], change).err().map(|error| format!("{error:?}"));
        assert!(refused.as_ref().is_some_and(|text| text.contains(said)), "{change}: {refused:?}");
    }
    Ok(())
}
