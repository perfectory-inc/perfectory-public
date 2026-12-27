//! The register kinds' rules on synthetic inputs (PNUs under `99999`): newest first, a tie once,
//! blanks null, a renumbered code on the served parcel, an unserved PNU left out, the bytes Spark
//! writes, the partial diff, and where the 총괄표제부 and the demolition reports trim.

use duckdb::Connection;
use sha2::{Digest, Sha256};

use super::{json_paths, schema_paths};
use crate::{dataset_stage::DatasetStage, kind_versions_stage::KindVersionsStage};

const EDITION: &str = "synthetic__parcel-209906";
const SITE_PNU: &str = "9999910100100010000";
const MOVED_PNU: &str = "9999910300100010000";

/// The stage of the folder these rules are the documents of.
fn register_masters() -> anyhow::Result<&'static DatasetStage> {
    crate::dataset_folders::stage("by-pnu/register-masters")
}

fn demolitions() -> anyhow::Result<&'static DatasetStage> {
    crate::dataset_folders::stage("by-pnu/demolitions")
}

/// The registers a document lists.
const RECORD_BOUND: u32 = 50;

fn site(key: &str, pnu: &str, area: &str, permit: &str, approval: &str, ingested: &str) -> String {
    format!(
        "('{key}', '{pnu}', '{area}', NULL, NULL, '공장', '1', '0', NULL, '{permit}', NULL, '{approval}', \
         '202610', TIMESTAMP '{ingested}', NULL)"
    )
}

fn load(connection: &Connection, sites: &[String]) -> anyhow::Result<()> {
    connection.execute_batch(crate::place_id_join::TEST_BRIDGE)?;
    let places =
        crate::place_id_join::test_places(&[SITE_PNU, MOVED_PNU], &["9999910100100020000"]);
    connection.execute_batch(&format!(
        "{places} \
         CREATE OR REPLACE TABLE silver_legal_dong_code_change (kind VARCHAR, old_code VARCHAR, \
           new_code VARCHAR, level VARCHAR, effective_date VARCHAR, source VARCHAR); \
         INSERT INTO silver_legal_dong_code_change VALUES \
           ('pair', '9999910200', '9999910300', 'eupmyeondong', '2099-01-01', 'official:x'); \
         CREATE OR REPLACE TABLE silver_building_register_master (mgmt_key VARCHAR, pnu VARCHAR, \
           plot_area_m2 VARCHAR, building_area_m2 VARCHAR, total_floor_area_m2 VARCHAR, \
           main_purpose_name VARCHAR, main_building_count VARCHAR, annex_building_count VARCHAR, \
           parking_count VARCHAR, permit_date VARCHAR, start_date VARCHAR, use_approval_date VARCHAR, \
           vintage VARCHAR, ingested_at_utc TIMESTAMP, row_state VARCHAR); \
         INSERT INTO silver_building_register_master VALUES {};",
        sites.join(", ")
    ))?;
    Ok(())
}

fn sites() -> Vec<String> {
    vec![
        // An older version of s1: only the newest counts.
        site("s1", SITE_PNU, "1.0", "", "20200101", "2099-01-01"),
        site("s1", SITE_PNU, " 12.5 ", "", "20200101", "2099-01-02"),
        // The same current row twice (a tie the contract keeps): one site.
        site("s1", SITE_PNU, " 12.5 ", "", "20200101", "2099-01-02"),
        site("s2", SITE_PNU, "30", "20210101", "", "2099-01-02"),
        // Under the code a reorganization renumbered into the served 10300.
        site("s3", "9999910200100010000", "7", "", "", "2099-01-02"),
        // A PNU the served edition does not hold.
        site("s4", "9999910100100020000", "9", "", "", "2099-01-02"),
    ]
}

fn built(connection: &Connection) -> anyhow::Result<Vec<(String, String, i64, String)>> {
    Ok(connection
        .prepare(
            "SELECT pnu, register_masters_json, register_master_total, row_digest FROM built ORDER BY pnu",
        )?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<Vec<_>, _>>()?)
}

fn record(area: &str, permit: &str, approval: &str) -> String {
    let text = |value: &str| {
        if value.is_empty() {
            "null".to_owned()
        } else {
            format!("\"{value}\"")
        }
    };
    format!(
        "{{\"plot_area_m2\":{},\"building_area_m2\":null,\"total_floor_area_m2\":null,\
         \"main_purpose_name\":\"공장\",\"main_building_count\":\"1\",\"annex_building_count\":\"0\",\
         \"parking_count\":null,\"permit_date\":{},\"start_date\":null,\"use_approval_date\":{}}}",
        text(area),
        text(permit),
        text(approval)
    )
}

#[test]
fn a_document_is_spark_s_bytes_newest_first_with_blanks_null() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, &sites())?;
    let read =
        crate::kind_versions_stage::read_for_test(register_masters()?, &connection, EDITION, "")?;
    assert_eq!((read.served_parcels, read.rows), (2, 4));
    register_masters()?.build(
        &connection,
        true,
        "999990000000000001",
        "2099-01-03T00:00:00Z",
    )?;
    crate::kind_versions_stage::ensure_no_commit_tables(&connection)?;
    let rows = built(&connection)?;
    // s4's PNU is not served; s3 lands on the served code.
    let pnus: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(pnus, [SITE_PNU, MOVED_PNU]);
    let (_, document, total, digest) = &rows[0];
    // s2 (permit 2021) before s1 (approval 2020); s1's padded area trimmed, its blank permit null.
    let expected = format!(
        "{{\"records\":[{},{}]}}",
        record("30", "20210101", ""),
        record("12.5", "", "20200101")
    );
    assert_eq!(document, &expected);
    assert_eq!(*total, 2);
    // Spark's row_digest: to_json of the content columns, the null attached_via left out.
    let content = format!(
        "{{\"pnu\":\"{SITE_PNU}\",\"register_masters_json\":{},\"register_master_total\":2}}",
        serde_json::to_string(&expected)?
    );
    assert_eq!(digest, &format!("{:x}", Sha256::digest(content.as_bytes())));
    Ok(())
}

/// The 총괄표제부 lane's `spark_held_test`: the document this stage writes carries
/// exactly the fields of the subject's registered schema, as the deleted Spark job's test held it.
#[test]
fn a_register_master_document_carries_exactly_the_registry_s_fields() -> anyhow::Result<()> {
    let schema: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../contracts/schema-registry/parcel_register_masters_by_pnu/1/1.schema.json"
    ))?;
    let mut recorded = std::collections::BTreeSet::new();
    schema_paths(
        &schema["properties"]["register_masters"],
        "register_masters",
        &mut recorded,
    );
    let connection = Connection::open_in_memory()?;
    load(&connection, &sites())?;
    crate::kind_versions_stage::read_for_test(register_masters()?, &connection, EDITION, "")?;
    register_masters()?.build(
        &connection,
        true,
        "999990000000000001",
        "2099-01-03T00:00:00Z",
    )?;
    let rows = built(&connection)?;
    let mut written = std::collections::BTreeSet::new();
    json_paths(
        &serde_json::from_str(&rows[0].1)?,
        "register_masters",
        &mut written,
    );
    assert_eq!(written, recorded);
    Ok(())
}

/// The build loads one 시도 of the spool at a time; a 시도 the spool holds nothing of loads empty
/// tables, so a 시도 only the head holds is diffed against an empty build.
#[test]
fn a_spool_is_loaded_one_sido_at_a_time_and_an_absent_sido_loads_empty() -> anyhow::Result<()> {
    use crate::kind_versions_stage::{load_region, spool};
    use crate::parcel_nearby_stage::Source;
    let connection = Connection::open_in_memory()?;
    load(&connection, &sites())?;
    let dir = tempfile::tempdir()?;
    let spooled = spool(
        register_masters()?,
        &connection,
        &Source::Local,
        EDITION,
        "",
        dir.path(),
    )?;
    assert_eq!(spooled.sidos.iter().collect::<Vec<_>>(), ["99"]);
    assert!(dir.path().join("served").join("sido=99").is_dir());
    assert_eq!(
        load_region(register_masters()?, &connection, dir.path(), "", "99")?,
        4
    );
    assert_eq!(
        load_region(register_masters()?, &connection, dir.path(), "", "98")?,
        0
    );
    let (served, built): (i64, i64) = connection.query_row(
        "SELECT (SELECT count(*) FROM served), (SELECT count(*) FROM built)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((served, built), (0, 0));
    assert!(load_region(register_masters()?, &connection, dir.path(), "", "9'").is_err());
    Ok(())
}

#[test]
fn a_parcel_keeps_the_newest_sites_up_to_the_bound_and_counts_all() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    let many: Vec<String> = (0..RECORD_BOUND + 4)
        .map(|n| {
            site(
                &format!("k{n:03}"),
                SITE_PNU,
                "1",
                "",
                &format!("2000{:04}", 101 + n),
                "2099-01-02",
            )
        })
        .collect();
    load(&connection, &many)?;
    crate::kind_versions_stage::read_for_test(register_masters()?, &connection, EDITION, "")?;
    register_masters()?.build(
        &connection,
        true,
        "999990000000000001",
        "2099-01-03T00:00:00Z",
    )?;
    let rows = built(&connection)?;
    let document: serde_json::Value = serde_json::from_str(&rows[0].1)?;
    let records = document["records"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        (records.len(), rows[0].2),
        (RECORD_BOUND as usize, i64::from(RECORD_BOUND + 4))
    );
    assert_eq!(
        records[0]["use_approval_date"],
        format!("2000{:04}", 101 + RECORD_BOUND + 3)
    );
    Ok(())
}

#[test]
fn a_partial_run_names_the_pnus_whose_sites_or_parcels_changed() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, &sites())?;
    crate::kind_versions_stage::read_for_test(register_masters()?, &connection, EDITION, "_old")?;
    // s2 moved from the site PNU to the renumbered one; s1 is unchanged.
    let mut moved = sites();
    moved[3] = site(
        "s2",
        "9999910200100010000",
        "30",
        "20210101",
        "",
        "2099-01-03",
    );
    load(&connection, &moved)?;
    crate::kind_versions_stage::read_for_test(register_masters()?, &connection, EDITION, "")?;
    assert_eq!(
        crate::kind_versions_stage::changed_for_test(register_masters()?, &connection)?,
        2
    );
    register_masters()?.build(
        &connection,
        false,
        "999990000000000002",
        "2099-01-04T00:00:00Z",
    )?;
    let rows = built(&connection)?;
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].2, rows[1].2), (1, 2));
    // Nothing changed: no PNU to rebuild.
    crate::kind_versions_stage::read_for_test(register_masters()?, &connection, EDITION, "_old")?;
    assert_eq!(
        crate::kind_versions_stage::changed_for_test(register_masters()?, &connection)?,
        0
    );
    Ok(())
}

/// A number the ledgers held without a parcel on the map gets its place later: a partial run builds that
/// number alone, and its row beside the base's rows is what the whole build leaves.
#[test]
fn a_number_placed_later_is_built_alone_and_as_the_whole_build_has_it() -> anyhow::Result<()> {
    const LATER: &str = "9999910100100020000";
    let connection = Connection::open_in_memory()?;
    let stage = register_masters()?;
    let read = |suffix: &str| {
        crate::kind_versions_stage::read_for_test(stage, &connection, EDITION, suffix)
    };
    let build = |all: bool| -> anyhow::Result<Vec<(String, String, i64, String)>> {
        stage.build(
            &connection,
            all,
            "999990000000000001",
            "2099-01-03T00:00:00Z",
        )?;
        built(&connection)
    };
    load(&connection, &sites())?;
    connection.execute_batch(&format!(
        "DELETE FROM gold_place_id_registry WHERE place_id = '{LATER}';"
    ))?;
    read("_old")?;
    read("")?;
    let mut rows = build(true)?;
    assert!(rows.iter().all(|row| row.0 != LATER));
    connection.execute_batch(&format!(
        "{} INSERT INTO gold_place_id_bridge VALUES ('parcel', '99', '{LATER}', '{LATER}', \
           '2099-02-01', NULL, 'synthetic-release', TIMESTAMP '2099-02-01', 1);",
        crate::place_id_join::test_place_rows("current", &[LATER])
    ))?;
    read("")?;
    assert_eq!(
        crate::kind_versions_stage::changed_for_test(stage, &connection)?,
        1
    );
    let alone = build(false)?;
    let numbers: Vec<&str> = alone.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(numbers, [LATER]);
    rows.extend(alone);
    rows.sort();
    // A read empties the build's table, as each run's does.
    read("")?;
    assert_eq!(rows, build(true)?);
    Ok(())
}

/// A made-up demolition report of the site parcel, its 멸실일 and 연면적 as given.
fn report(key: &str, kind: &str, loss: &str, area: &str) -> String {
    format!(
        "('{key}', '{SITE_PNU}', '{kind}', NULL, NULL, '{loss}', '{area}', '1', '공장', NULL, \
         '202610', TIMESTAMP '2099-01-02', NULL)"
    )
}

/// A made-up closed register of the site parcel, approved on 1990-01-01.
fn closed(key: &str, kind: &str, day: &str, area: &str) -> String {
    format!(
        "('{key}', '{SITE_PNU}', '{kind}', '{day}', '{area}', '창고시설', '벽돌구조', '19900101', \
         '202610', TIMESTAMP '2099-01-02', NULL)"
    )
}

/// What the demolition document reads: the reports, the closed registers and the 연면적 of a building that stands on the
/// site parcel, approved the same day as the closed ones.
fn gone(reports: &[String], closed: &[String], standing: &str) -> String {
    let insert = |table: &str, rows: &[String]| {
        if rows.is_empty() {
            String::new()
        } else {
            format!("INSERT INTO {table} VALUES {};", rows.join(", "))
        }
    };
    format!(
        "CREATE OR REPLACE TABLE silver_building_permit_demolition_loss (mgmt_key VARCHAR, pnu VARCHAR, \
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
         INSERT INTO silver_building_register_title VALUES ('b1', '{SITE_PNU}', '19900101', {standing}, 's', \
           TIMESTAMP '2099-01-02', TIMESTAMP '2099-01-02', NULL); {}{}",
        insert("silver_building_permit_demolition_loss", reports),
        insert("silver_building_register_closed_main", closed),
    )
}

/// The site parcel's document of what [`gone`] loaded.
fn gone_document(connection: &Connection) -> anyhow::Result<(String, i64)> {
    crate::kind_versions_stage::read_for_test(demolitions()?, connection, EDITION, "")?;
    demolitions()?.build(
        connection,
        true,
        "999990000000000001",
        "2099-01-03T00:00:00Z",
    )?;
    Ok(connection.query_row(
        "SELECT demolitions_json, demolition_total FROM built",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

/// A report and a 말소 are two facts of one building only when nothing says they are two: one to one, the same 연면적,
/// within three years. Each case stands apart by its 연면적.
#[test]
fn a_struck_out_register_joins_one_report_of_its_building_or_stands_alone() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    load(&connection, &sites())?;
    let reports = [
        // Two buildings of one 연면적, one of them reported.
        report("d1", "철거", "20200301", "10"),
        // No 연면적 names no building.
        report("d2", "철거", "20200301", "0"),
        // Four years before the register was struck out: an earlier building.
        report("d3", "멸실", "20160101", "30"),
        // A report without a day.
        report("d4", "멸실", "", "40"),
    ];
    let registers = [
        closed("c1", "말소", "20200401", "10.00"),
        closed("c2", "말소", "20200401", "10.00"),
        closed("c3", "말소", "20200401", "0"),
        closed("c4", "말소", "20200401", "30"),
        closed("c5", "말소", "20200401", "40"),
        // The building may stand, the word is defined nowhere, and the last one does stand.
        closed("c6", "폐쇄", "20200401", "50"),
        closed("c7", "일부말소", "20200401", "60"),
        closed("c8", "말소", "20200401", "70"),
    ];
    connection.execute_batch(&gone(&reports, &registers, "70"))?;
    let (document, total) = gone_document(&connection)?;
    let document: serde_json::Value = serde_json::from_str(&document)?;
    let text =
        |record: &serde_json::Value, field: &str| record[field].as_str().unwrap_or("-").to_owned();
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
            .map(|field| text(record, field))
            .join(" ")
        })
        .collect();
    told.sort();
    assert_eq!(
        told,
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

/// The demolition reports remove duplicates and rank on the provider's text and trim only what the document writes: a
/// report padded with spaces is another report than the same one unpadded, and both are written trimmed.
#[test]
fn demolition_reports_are_distinct_on_the_provider_s_text_and_written_trimmed() -> anyhow::Result<()>
{
    let connection = Connection::open_in_memory()?;
    // The parcels and the code change table; the 총괄표제부 rows are not read here.
    load(&connection, &sites())?;
    let reports = [
        report("d1", " 철거 ", "20200101", "10"),
        report("d2", "철거", "20200101", "10"),
        // The same report under two keys: one report.
        report("d3", "멸실", "20210101", "10"),
        report("d4", "멸실", "20210101", "10"),
    ];
    connection.execute_batch(&gone(&reports, &[], "70"))?;
    let (document, total) = gone_document(&connection)?;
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
    // The lane's `spark_held_test`: exactly the registered schema's fields, as
    // the deleted Spark job's test held it.
    let schema: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../contracts/schema-registry/parcel_demolitions_by_pnu/1/2.schema.json"
    ))?;
    let (mut recorded, mut written) = (
        std::collections::BTreeSet::new(),
        std::collections::BTreeSet::new(),
    );
    crate::dataset_stage::tests::schema_paths(
        &schema["properties"]["demolitions"],
        "demolitions",
        &mut recorded,
    );
    crate::dataset_stage::tests::json_paths(
        &serde_json::from_str(&document)?,
        "demolitions",
        &mut written,
    );
    assert_eq!(written, recorded);
    Ok(())
}
