//! The filter attributes' rules on synthetic inputs (PNUs under `99999`, dates in 2099): each
//! column read from its Gold's current row, the deals the precision bar does not place left out of
//! the last trade month, a served parcel no place holds left out, and the bar read from the 실거래
//! contract rather than written here.

use duckdb::Connection;
use serde_json::json;

use crate::{
    dataset_stage::DatasetStage,
    kind_versions_stage::{
        changed_for_test, ensure_no_commit_tables, read_for_test, KindVersionsStage,
    },
    real_transaction_placement_stage::{CANDIDATE, LINKED, SCORED_GRADE},
};

const EDITION: &str = "synthetic__parcel-209906";
const P1: &str = "9999910100100010000";
const P2: &str = "9999910100100020000";
/// Served, but the bridge places it nowhere: no row.
const UNPLACED: &str = "9999910100100030000";

fn folder() -> anyhow::Result<&'static DatasetStage> {
    crate::dataset_folders::stage("by-pnu/filter-attributes")
}

/// A deal of a 실거래 document: dataset, contract date, cancelled, grade.
fn deal(
    dataset: &str,
    date: &str,
    cancelled: bool,
    grade: &str,
    tier: Option<&str>,
) -> serde_json::Value {
    json!({"dataset_slug": dataset, "deal_date": date, "cancelled": cancelled,
           "place_identity_grade": grade, "place_tier": tier})
}

fn load(connection: &Connection) -> anyhow::Result<()> {
    let industrial = "real_transaction_industrial_trade";
    let p1_deals = json!({"transactions": [
        deal(industrial, "2099-05-03", false, "code_exact", None),
        deal(industrial, "2099-09-01", true, "code_exact", None),
        // A scored masked lot left a candidate is not confirmed.
        deal(industrial, "2099-11-01", false, SCORED_GRADE, Some(CANDIDATE)),
    ]});
    let p2_deals = json!({"transactions": [
        // A linked one is: its band reached the contract's bar.
        deal(industrial, "2099-06-01", false, SCORED_GRADE, Some(LINKED)),
        deal(industrial, "2099-08-01", false, SCORED_GRADE, Some(CANDIDATE)),
    ]});
    let places = crate::place_id_join::test_places(&[P1, P2, UNPLACED], &[]);
    connection.execute_batch(&format!(
        r#"
{places}
CREATE OR REPLACE TABLE silver_legal_dong_code_change (kind VARCHAR, old_code VARCHAR, new_code VARCHAR,
  level VARCHAR, effective_date VARCHAR, source VARCHAR);
CREATE OR REPLACE TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, code VARCHAR,
  valid_from VARCHAR, valid_to VARCHAR, release_id VARCHAR, published_at_utc TIMESTAMP,
  version_seq BIGINT);
INSERT INTO gold_place_id_bridge VALUES
  ('parcel', '99', 'P-ONE', '{P1}', '2099-01-01', NULL, 'synthetic-release', TIMESTAMP '2099-01-01', 1),
  ('parcel', '99', 'P-TWO', '{P2}', '2099-01-01', NULL, 'synthetic-release', TIMESTAMP '2099-01-01', 1);
CREATE OR REPLACE TABLE gold_parcel_profile (pnu VARCHAR, characteristics_json VARCHAR,
  zonings_json VARCHAR, price_json VARCHAR, version_seq BIGINT, row_state VARCHAR);
INSERT INTO gold_parcel_profile VALUES
  ('{P1}', '{{"land_category": "전", "area_m2": 1.0}}', NULL, NULL, 1, NULL),
  ('{P1}', '{{"land_category": "공장용지", "area_m2": 1234.5}}',
   '[{{"zone_code": "UQA220", "inclusion_code": "1"}}, {{"zone_code": "UQA122", "inclusion_code": "1"}},
     {{"zone_code": "UQA111", "inclusion_code": "2"}}]',
   '{{"price_per_m2": 123000, "base_year": 2099}}', 2, NULL),
  ('{P2}', '{{"land_category": "없는이름"}}', '[]', NULL, 1, NULL);
CREATE OR REPLACE TABLE gold_building_profile (pnu VARCHAR, buildings_json VARCHAR, version_seq BIGINT,
  row_state VARCHAR);
INSERT INTO gold_building_profile VALUES
  ('{P1}', '[]', 1, NULL), ('{P1}', '[{{"title": "x"}}]', 2, NULL),
  ('{P2}', '[{{"title": "x"}}]', 1, NULL), ('{P2}', '[{{"title": "x"}}]', 2, 'removed');
CREATE OR REPLACE TABLE gold_parcel_real_transaction (pnu VARCHAR, real_transaction_json VARCHAR,
  version_seq BIGINT, row_state VARCHAR);
INSERT INTO gold_parcel_real_transaction VALUES ('{P1}', '{p1}', 1, NULL), ('{P2}', '{p2}', 1, NULL);
"#,
        p1 = p1_deals.to_string().replace('\'', "''"),
        p2 = p2_deals.to_string().replace('\'', "''"),
    ))?;
    Ok(())
}

/// The built rows: pnu, place id, jimok, area, zone, price, last trade month, has building.
type Built = (
    String,
    String,
    Option<String>,
    Option<f64>,
    Option<String>,
    Option<i64>,
    Option<String>,
    bool,
);

#[test]
fn each_attribute_is_read_from_its_gold_s_current_row() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection)?;
    let read = read_for_test(folder()?, &connection, EDITION, "")?;
    assert_eq!(read.served_parcels, 3);
    folder()?.build(
        &connection,
        true,
        "999990000000000001",
        "2099-03-01T00:00:00Z",
    )?;
    ensure_no_commit_tables(&connection)?;
    let rows: Vec<Built> = connection
        .prepare(
            "SELECT pnu, place_id, jimok, area, zone, price, last_trade_ym, has_building \
             FROM built ORDER BY pnu",
        )?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        rows,
        [
            // The newer profile; the lowest included zone; the uncancelled deal its code placed (the
            // cancelled one and the scored candidate are not counted); the newer building row names
            // a title.
            (
                P1.to_owned(),
                "P-ONE".to_owned(),
                Some("09".to_owned()),
                Some(1234.5),
                Some("UQA122".to_owned()),
                Some(123_000),
                Some("209905".to_owned()),
                true,
            ),
            // A name the 지목 table does not hold is null; no included zone, no price; the linked
            // deal, not the later candidate; its building row was removed.
            (
                P2.to_owned(),
                "P-TWO".to_owned(),
                None,
                None,
                None,
                None,
                Some("209906".to_owned()),
                false,
            ),
        ]
    );
    let digests: i64 = connection.query_row(
        "SELECT count(DISTINCT row_digest) FROM built WHERE row_digest IS NOT NULL",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(digests, 2);
    Ok(())
}

/// A document is large and few of its values are filtered on: a change of another of its fields builds no parcel again.
#[test]
fn a_partial_run_follows_the_filtered_values_alone() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection)?;
    read_for_test(folder()?, &connection, EDITION, "_old")?;
    for (document, moved) in [
        (
            r#"{"land_category": "공장용지", "area_m2": 1234.5, "shape": "x"}"#,
            0,
        ),
        (r#"{"land_category": "대", "area_m2": 1234.5}"#, 1),
    ] {
        connection.execute(
            "INSERT INTO gold_parcel_profile SELECT pnu, ?, zonings_json, price_json, version_seq + 1, NULL \
             FROM gold_parcel_profile WHERE pnu = ? ORDER BY version_seq DESC LIMIT 1",
            [document, P1],
        )?;
        read_for_test(folder()?, &connection, EDITION, "")?;
        assert_eq!(
            changed_for_test(folder()?, &connection)?,
            moved,
            "{document}"
        );
    }
    Ok(())
}

/// The versions tables forbid two newest rows of one parcel: a step that reads one stops the build.
#[test]
fn two_newest_rows_of_one_parcel_stop_the_build() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection)?;
    connection.execute_batch(&format!(
        "INSERT INTO gold_building_profile VALUES ('{P1}', '[]', 2, NULL)"
    ))?;
    let refused = read_for_test(folder()?, &connection, EDITION, "");
    assert!(refused.is_err_and(|error| format!("{error:#}").contains("tie on their version order")));
    Ok(())
}
