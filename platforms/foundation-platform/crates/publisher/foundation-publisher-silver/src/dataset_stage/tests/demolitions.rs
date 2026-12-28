//! The demolition kind's rules on synthetic inputs (PNUs under `99999`): a report and a 말소 of one building once, a
//! building that stands left out, the rows of a place whichever of its numbers their sources wrote, a number no place
//! holds left out, and where the reports trim.

use duckdb::Connection;

use super::{json_paths, schema_paths};
use crate::{
    dataset_stage::DatasetStage,
    kind_versions_stage::{read_for_test, KindVersionsStage},
    place_door::test_places,
};

const EDITION: &str = "synthetic__parcel-209906";
/// The number the site shows, the one it had before, and one no place holds.
const SITE: &str = "9999910300100010000";
const SITE_BEFORE: &str = "9999910200100010000";
const NO_PLACE: &str = "9999910100100020000";

/// The stage of the folder these rules are the documents of.
fn folder() -> anyhow::Result<&'static DatasetStage> {
    crate::dataset_folders::stage("by-pnu/demolitions")
}

/// A made-up demolition report of the lot `pnu`, its 멸실일 and 연면적 as given.
fn report(key: &str, pnu: &str, kind: &str, loss: &str, area: &str) -> String {
    format!(
        "('{key}', '{pnu}', '{kind}', NULL, NULL, '{loss}', '{area}', '1', '공장', NULL, \
         '202610', TIMESTAMP '2099-01-02', NULL)"
    )
}

/// A made-up closed register of the lot `pnu`, approved on 1990-01-01.
fn closed(key: &str, pnu: &str, kind: &str, day: &str, area: &str) -> String {
    format!(
        "('{key}', '{pnu}', '{kind}', '{day}', '{area}', '창고시설', '벽돌구조', '19900101', \
         '202610', TIMESTAMP '2099-01-02', NULL)"
    )
}

/// The documents of the reports and the closed registers, and of a building of the 연면적 `standing` that stands on the
/// site, approved the same day as the closed ones: each its place, the number it shows, the document and its total.
fn documents(
    reports: &[String],
    closed: &[String],
    standing: &str,
) -> anyhow::Result<Vec<(String, String, String, i64)>> {
    let connection = Connection::open_in_memory()?;
    let insert = |table: &str, rows: &[String]| {
        if rows.is_empty() {
            String::new()
        } else {
            format!("INSERT INTO {table} VALUES {};", rows.join(", "))
        }
    };
    connection.execute_batch(&format!(
        "{places} \
         CREATE OR REPLACE TABLE silver_building_permit_demolition_loss (mgmt_key VARCHAR, pnu VARCHAR, \
           demolition_kind_name VARCHAR, demolition_start_date VARCHAR, demolition_end_date VARCHAR, \
           demolition_loss_date VARCHAR, total_floor_area_m2 VARCHAR, building_count VARCHAR, \
           main_purpose_name VARCHAR, structure_name VARCHAR, vintage VARCHAR, ingested_at_utc TIMESTAMP, \
           row_state VARCHAR); \
         CREATE OR REPLACE TABLE silver_building_register_closed_main (mgmt_key VARCHAR, pnu VARCHAR, \
           closure_kind_name VARCHAR, closure_date VARCHAR, tot_area VARCHAR, main_purps_cd_nm VARCHAR, \
           strct_cd_nm VARCHAR, use_apr_day VARCHAR, vintage VARCHAR, ingested_at_utc TIMESTAMP, \
           row_state VARCHAR); \
         CREATE OR REPLACE TABLE silver_building_register_title (mgm_bldrgst_pk VARCHAR, pnu VARCHAR, \
           approval_date_raw VARCHAR, floor_area_m2 DOUBLE, source_snapshot_id VARCHAR, \
           valid_from_utc TIMESTAMP, ingested_at_utc TIMESTAMP, row_state VARCHAR); \
         INSERT INTO silver_building_register_title VALUES ('b1', '{SITE}', '19900101', {standing}, 's', \
           TIMESTAMP '2099-01-02', TIMESTAMP '2099-01-02', NULL); {}{}",
        insert("silver_building_permit_demolition_loss", reports),
        insert("silver_building_register_closed_main", closed),
        places = test_places(&[("P-SITE", "9999910200", &[SITE, SITE_BEFORE])]),
    ))?;
    read_for_test(folder()?, &connection, EDITION, "")?;
    folder()?.build(
        &connection,
        true,
        "999990000000000001",
        "2099-01-03T00:00:00Z",
    )?;
    let rows = connection
        .prepare(
            "SELECT place_id, pnu, demolitions_json, demolition_total FROM built ORDER BY place_id",
        )?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// The site's document, the only one, and its total.
fn document(
    reports: &[String],
    closed: &[String],
    standing: &str,
) -> anyhow::Result<(String, i64)> {
    let mut rows = documents(reports, closed, standing)?;
    let (place, pnu, document, total) = rows.pop().unwrap_or_default();
    assert_eq!(
        (place.as_str(), pnu.as_str(), rows.len()),
        ("P-SITE", SITE, 0)
    );
    Ok((document, total))
}

/// What each record of `document` says of its building, in the order of the text.
fn told(document: &str) -> anyhow::Result<Vec<String>> {
    let document: serde_json::Value = serde_json::from_str(document)?;
    let mut told: Vec<String> = document["records"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|record| {
            [
                "total_floor_area_m2",
                "demolition_kind_name",
                "register_closure_kind_name",
                "register_closure_date",
                "main_purpose_name",
            ]
            .map(|field| record[field].as_str().unwrap_or("-"))
            .join(" ")
        })
        .collect();
    told.sort();
    Ok(told)
}

/// A report and a 말소 are two facts of one building only when nothing says they are two: one to one, the same 연면적,
/// within three years. Each case stands apart by its 연면적.
#[test]
fn a_struck_out_register_joins_one_report_of_its_building_or_stands_alone() -> anyhow::Result<()> {
    let reports = [
        // Two buildings of one 연면적, one of them reported.
        report("d1", SITE, "철거", "20200301", "10"),
        // No 연면적 names no building.
        report("d2", SITE, "철거", "20200301", "0"),
        // Four years before the register was struck out: an earlier building.
        report("d3", SITE, "멸실", "20160101", "30"),
        // A report without a day.
        report("d4", SITE, "멸실", "", "40"),
    ];
    let registers = [
        closed("c1", SITE, "말소", "20200401", "10.00"),
        closed("c2", SITE, "말소", "20200401", "10.00"),
        closed("c3", SITE, "말소", "20200401", "0"),
        closed("c4", SITE, "말소", "20200401", "30"),
        closed("c5", SITE, "말소", "20200401", "40"),
        // The building may stand, the word is defined nowhere, and the last one does stand.
        closed("c6", SITE, "폐쇄", "20200401", "50"),
        closed("c7", SITE, "일부말소", "20200401", "60"),
        closed("c8", SITE, "말소", "20200401", "70"),
    ];
    let (document, total) = document(&reports, &registers, "70")?;
    assert_eq!(
        told(&document)?,
        [
            "0 - 말소 20200401 창고시설",
            "0 철거 - - 공장",
            "10 철거 말소 20200401 공장",
            "10.00 - 말소 20200401 창고시설",
            "30 - 말소 20200401 창고시설",
            "30 멸실 - - 공장",
            "40 멸실 말소 20200401 공장",
        ]
    );
    assert_eq!(total, 7);
    Ok(())
}

/// A report and a register written under two numbers of one place are of one lot, as is the building that stands there.
#[test]
fn the_rows_of_a_place_meet_whichever_number_their_sources_wrote() -> anyhow::Result<()> {
    let reports = [
        report("d1", SITE_BEFORE, "철거", "20200301", "10"),
        // The same report issued again under the new number.
        report("d2", SITE_BEFORE, "멸실", "20210301", "20"),
        report("d3", SITE, "멸실", "20210301", "20"),
        report("d4", NO_PLACE, "철거", "20200301", "30"),
    ];
    let registers = [
        closed("c1", SITE, "말소", "20200401", "10"),
        // Stands under the new number.
        closed("c2", SITE_BEFORE, "말소", "20200401", "70"),
        closed("c3", NO_PLACE, "말소", "20200401", "30"),
    ];
    let (document, total) = document(&reports, &registers, "70")?;
    assert_eq!(
        told(&document)?,
        ["10 철거 말소 20200401 공장", "20 멸실 - - 공장"]
    );
    assert_eq!(total, 2);
    Ok(())
}

/// The demolition reports remove duplicates and rank on the provider's text and trim only what the document writes: a
/// report padded with spaces is another report than the same one unpadded, and both are written trimmed.
#[test]
fn reports_are_distinct_on_the_provider_s_text_and_written_trimmed() -> anyhow::Result<()> {
    let reports = [
        report("d1", SITE, " 철거 ", "20200101", "10"),
        report("d2", SITE, "철거", "20200101", "10"),
        // The same report under two keys: one report.
        report("d3", SITE, "멸실", "20210101", "10"),
        report("d4", SITE, "멸실", "20210101", "10"),
    ];
    let (document, total) = document(&reports, &[], "70")?;
    let record = |kind: &str, loss: &str| {
        format!(
            "{{\"demolition_kind_name\":\"{kind}\",\"demolition_start_date\":null,\
             \"demolition_end_date\":null,\"demolition_loss_date\":\"{loss}\",\
             \"total_floor_area_m2\":\"10\",\"building_count\":\"1\",\"main_purpose_name\":\"공장\",\
             \"structure_name\":null,\"register_closure_kind_name\":null,\"register_closure_date\":null,\
             \"use_approval_date\":null}}"
        )
    };
    // The 2021 loss first; of the two 2020 ones the padded text sorts before the plain (a space
    // before any letter), and both are written trimmed.
    assert_eq!(
        document,
        format!(
            "{{\"records\":[{},{},{}]}}",
            record("멸실", "20210101"),
            record("철거", "20200101"),
            record("철거", "20200101")
        )
    );
    assert_eq!(total, 3);
    // Exactly the registered schema's fields.
    let schema: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../contracts/schema-registry/parcel_demolitions_by_pnu/1/2.schema.json"
    ))?;
    let (mut recorded, mut written) = (
        std::collections::BTreeSet::new(),
        std::collections::BTreeSet::new(),
    );
    schema_paths(
        &schema["properties"]["demolitions"],
        "demolitions",
        &mut recorded,
    );
    json_paths(
        &serde_json::from_str(&document)?,
        "demolitions",
        &mut written,
    );
    assert_eq!(written, recorded);
    Ok(())
}
