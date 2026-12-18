//! The filter attributes' rules on synthetic inputs (PNUs under `99999`, dates in 2099): each
//! column read from its Gold's current row, the deals the precision bar does not place left out of
//! the last trade month, a served parcel no place holds left out, and the bar read from the 실거래
//! contract rather than written here.

use duckdb::Connection;
use serde_json::json;

use super::*;
use crate::kind_versions_stage::{ensure_no_commit_tables, read_for_test, KindVersionsStage};

const EDITION: &str = "synthetic__parcel-209906";
const P1: &str = "9999910100100010000";
const P2: &str = "9999910100100020000";
/// Served, but the bridge places it nowhere: no row.
const UNPLACED: &str = "9999910100100030000";

/// A deal of a 실거래 document: dataset, contract date, cancelled, grade.
fn deal(dataset: &str, date: &str, cancelled: bool, grade: &str) -> serde_json::Value {
    json!({"dataset_slug": dataset, "deal_date": date, "cancelled": cancelled,
           "place_identity_grade": grade})
}

fn load(connection: &Connection) -> anyhow::Result<()> {
    let industrial = "real_transaction_industrial_trade";
    let p1_deals = json!({"transactions": [
        deal(industrial, "2099-05-03", false, "code_exact"),
        deal(industrial, "2099-09-01", true, "code_exact"),
        deal(industrial, "2099-11-01", false, MAIN_LOT_GROUP),
        // A dataset no level is measured on: the bar places none of its inferred deals.
        deal("synthetic_unmeasured", "2099-12-01", false, "inferred_attributes"),
    ]});
    let p2_deals = json!({"transactions": [
        deal("synthetic_unmeasured", "2099-06-01", false, "inferred_ownership_change"),
    ]});
    connection.execute_batch(&format!(
        r#"
CREATE OR REPLACE TABLE silver_parcel_boundary (pnu VARCHAR, geometry_wkb BLOB, source_snapshot_id VARCHAR,
  valid_to_utc TIMESTAMP);
INSERT INTO silver_parcel_boundary VALUES ('{P1}', NULL, '{EDITION}', NULL), ('{P2}', NULL, '{EDITION}', NULL),
  ('{UNPLACED}', NULL, '{EDITION}', NULL);
CREATE OR REPLACE TABLE silver_legal_dong_code_change (kind VARCHAR, old_code VARCHAR, new_code VARCHAR,
  level VARCHAR, effective_date VARCHAR, source VARCHAR);
CREATE OR REPLACE TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, code VARCHAR,
  valid_from VARCHAR, valid_to VARCHAR, release_id VARCHAR, published_at_utc TIMESTAMP);
INSERT INTO gold_place_id_bridge VALUES
  ('parcel', '99', 'P-ONE', '{P1}', '2099-01-01', NULL, 'synthetic-release', TIMESTAMP '2099-01-01'),
  ('parcel', '99', 'P-TWO', '{P2}', '2099-01-01', NULL, 'synthetic-release', TIMESTAMP '2099-01-01');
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
    let read = read_for_test(&PLACE_FILTER_ATTRIBUTES, &connection, EDITION, "")?;
    assert_eq!(read.served_parcels, 3);
    PLACE_FILTER_ATTRIBUTES.build(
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
            // cancelled one, the 본번 group's and the unmeasured inferred one are not counted); the
            // newer building row names a title.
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
            // A name the 지목 table does not hold is null; no included zone, no price, no placed
            // deal; its building row was removed.
            (
                P2.to_owned(),
                "P-TWO".to_owned(),
                None,
                None,
                None,
                None,
                None,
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

#[test]
fn the_precision_bar_is_the_real_transaction_contract_s() -> anyhow::Result<()> {
    let inference = inference()?;
    let grades = |inference: &Value| -> anyhow::Result<Vec<String>> {
        let mut found = Vec::new();
        for dataset in measured_datasets(inference) {
            for level in enabled_levels(inference, &dataset)? {
                found.push(format!("'{dataset}:{}'", level.grade));
            }
        }
        Ok(found)
    };
    let sql = confirmed_deal_sql(inference)?;
    for grade in grades(inference)? {
        assert_eq!(
            sql.contains(&grade),
            !grade.contains(MAIN_LOT_GROUP),
            "{grade} in {sql}"
        );
    }
    // With no bar every measured level is enabled: each but the 본번 group's places its deals.
    let mut open = inference.clone();
    open["precision_bar"] = json!(0.0);
    open["min_measured_rows"] = json!(0);
    let opened = confirmed_deal_sql(&open)?;
    let enabled = grades(&open)?;
    assert!(enabled.iter().any(|grade| !grade.contains(MAIN_LOT_GROUP)));
    for grade in enabled {
        assert_eq!(
            opened.contains(&grade),
            !grade.contains(MAIN_LOT_GROUP),
            "{grade} in {opened}"
        );
    }
    Ok(())
}
