//! The unit price folder on the building folder's synthetic registers: every document is the one the lane's stage builds
//! of the same inputs, a partial run builds what a whole one would, and a parcel's prices follow it to its new number.

use std::collections::{BTreeMap, BTreeSet};

use duckdb::Connection;

use super::building_profile::{parcel, setup, BEFORE, EDITION, PRICES, TITLES, UNITS};
use crate::{
    dataset_stage::DatasetStage,
    duckdb_parquet_stage::open_engine,
    kind_versions_stage::{partial_for_test, read_for_test, KindVersionsStage},
    unit_price_stage::{UNIT_PRICE, UNLINKED_BUILDING_ID},
};

fn folder() -> anyhow::Result<&'static DatasetStage> {
    crate::dataset_folders::stage("by-pnu/unit-price")
}

/// Each built (parcel, building)'s units, place and digest.
type Rows = BTreeMap<(String, String), (String, Option<String>, String)>;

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
        .prepare("SELECT pnu, building_id, units_json, place_id, row_digest FROM built")?
        .query_map([], |row| {
            Ok((
                (row.get(0)?, row.get(1)?),
                (row.get(2)?, row.get(3)?, row.get(4)?),
            ))
        })?
        .collect::<Result<_, _>>()?;
    let keyed: Rows = rows.iter().cloned().collect();
    assert_eq!(keyed.len(), rows.len(), "one row per parcel and building");
    Ok(keyed)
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
    assert_eq!(of_folder, documents(&UNIT_PRICE, &[], "")?);
    // Units under a building and under none, and a unit with more than one year, all occur.
    let unlinked = of_folder
        .keys()
        .filter(|(_, building)| building == UNLINKED_BUILDING_ID)
        .count();
    assert_eq!(unlinked, 8);
    assert!(of_folder.len() > unlinked);
    assert!(of_folder
        .values()
        .any(|(units, ..)| units.contains(r#"[{"base_date":"20110101""#)
            && units.contains(r#"{"base_date":"20100101""#)));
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
            .prepare("SELECT pnu FROM targets")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        assert!(!named.is_empty() && named.len() < 8, "{change}: {named:?}");
        let part = |rows: &Rows, named_ones: bool| -> Rows {
            rows.iter()
                .filter(|((pnu, _), _)| named.contains(pnu) == named_ones)
                .map(|(key, row)| (key.clone(), row.clone()))
                .collect()
        };
        assert!(build(folder()?, &connection, false)? == part(&whole, true), "{change}");
        assert!(part(&before, false) == part(&whole, false), "{change}");
    }
    Ok(())
}

/// The registers still name the number a parcel stood under before: its prices are under the number it stands under now.
#[test]
fn a_parcel_s_prices_follow_it_to_its_new_number() -> anyhow::Result<()> {
    let now = parcel(1);
    let change = format!(
        "UPDATE silver_building_register_title SET pnu = '{BEFORE}' WHERE pnu = '{now}'; \
         UPDATE silver_building_register_unit SET pnu = '{BEFORE}' WHERE pnu = '{now}';"
    );
    let moved = documents(folder()?, &[(&now, BEFORE, true)], &change)?;
    assert_eq!(moved, documents(folder()?, &[], "")?);
    Ok(())
}

/// A row that cannot be right stops the build, in the folder as in the stage, and the message names what is wrong.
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
        assert!(documents(&UNIT_PRICE, &[], change).is_err(), "{change}");
    }
    Ok(())
}
