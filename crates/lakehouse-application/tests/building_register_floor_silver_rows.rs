//! Contract tests for building-register floor Silver row normalization.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use foundation_shared_kernel::pnu::SigunguCrosswalk;
use lakehouse_application::{
    building_register_floor_silver_row_to_jsonl, normalize_building_register_floor_silver_rows,
    parse_building_register_floor_source_row_from_hub_bulk_text_line, BuildingRegisterFloorFacts,
    BuildingRegisterFloorSilverRowsInput, BuildingRegisterFloorSourceRow,
};
use lakehouse_domain::SILVER_BUILDING_REGISTER_FLOORS;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The line a fixture's stand-in record name stands for.
///
/// The fixtures name records `line-42` rather than carrying a bronze key and a separate
/// number.
fn fixture_line_number(source_record_id: &str) -> u64 {
    source_record_id
        .strip_prefix("line-")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0)
}

const FIXTURE_VALID_FROM_UTC: &str = "2026-06-20T00:00:00Z";
const FIXTURE_INGESTED_AT_UTC: &str = "2026-07-01T10:00:00Z";

#[test]
fn normalizes_building_register_floor_rows_into_silver_shape() -> TestResult {
    let rows =
        normalize_building_register_floor_silver_rows(&BuildingRegisterFloorSilverRowsInput {
            records: &[floor_row("line-42", "10", "지하", "2", Some("지층"))],
            source_snapshot_id: "hubgokr-building-register-floor-overview-20260620",
            bronze_object_key:
                "bronze/source=hubgokr__building_register_floor_overview/OPN209912310000000013.zip",
            valid_from_utc: parse_utc(FIXTURE_VALID_FROM_UTC)?,
            ingested_at_utc: parse_utc(FIXTURE_INGESTED_AT_UTC)?,
        })?;

    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    // Spelled out here rather than built, so this file pins the shape at least once instead of
    // comparing the production rule against itself: the natural key (pk, 층구분, 층번호) and its
    // first occurrence, not the file and line.
    assert_eq!(
        row.floor_row_id,
        "building-register-floor:nk1:9d06674013d160716ae3aa4c86a12959"
    );
    assert_eq!(row.mgm_bldrgst_pk, "SYNTHETIC-BUILDING-0001");
    assert_eq!(row.floor_type_code_raw, "10");
    assert_eq!(row.floor_type_name_raw, "지하");
    assert_eq!(row.floor_number_raw, "2");
    assert_eq!(row.floor_label_raw.as_deref(), Some("지층"));
    assert_eq!(row.floor_kind, "basement");
    assert_eq!(row.floor_number, Some(2));
    assert_eq!(row.floor_index, Some(-2));
    assert_eq!(row.source_record_id, "line-42");
    assert_eq!(
        row.source_snapshot_id,
        "hubgokr-building-register-floor-overview-20260620"
    );
    assert_eq!(
        row.bronze_object_key,
        "bronze/source=hubgokr__building_register_floor_overview/OPN209912310000000013.zip"
    );
    assert_eq!(row.source_line_number, Some(42));
    assert_eq!(row.valid_from_utc, parse_utc(FIXTURE_VALID_FROM_UTC)?);
    assert_eq!(row.ingested_at_utc, parse_utc(FIXTURE_INGESTED_AT_UTC)?);
    Ok(())
}

/// The name beside the number is kept as written and changes nothing: the land document weighs them.
#[test]
fn a_floor_is_what_its_code_and_number_say() -> TestResult {
    let rows =
        normalize_building_register_floor_silver_rows(&BuildingRegisterFloorSilverRowsInput {
            records: &[floor_row("line-43", "10", "지하", "1", Some("1층"))],
            source_snapshot_id: "hubgokr-building-register-floor-overview-20260620",
            bronze_object_key:
                "bronze/source=hubgokr__building_register_floor_overview/OPN209912310000000013.zip",
            valid_from_utc: parse_utc(FIXTURE_VALID_FROM_UTC)?,
            ingested_at_utc: parse_utc(FIXTURE_INGESTED_AT_UTC)?,
        })?;
    assert_eq!(rows[0].floor_index, Some(-1));
    assert_eq!(rows[0].floor_label_raw.as_deref(), Some("1층"));

    let line: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&building_register_floor_silver_row_to_jsonl(&rows[0])?)?;
    assert_eq!(
        line.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        SILVER_BUILDING_REGISTER_FLOORS
            .columns
            .iter()
            .map(|column| column.name)
            // the removal column is the release compare's, never a source row's; nothing writes
            // the display name any more, and the table drops it in the next deployment
            .filter(|name| !matches!(*name, "row_state" | "floor_display_ko"))
            .collect::<BTreeSet<_>>()
    );
    Ok(())
}

/// Two uses of one floor: an occurrence ranked over the whole release wins over the batch's own.
#[test]
fn a_ranked_occurrence_names_the_row() -> TestResult {
    let mut second = floor_row("line-43", "20", "지상", "1", Some("1층"));
    second.key_occurrence = Some(2);
    let first = floor_row("line-42", "20", "지상", "1", Some("1층"));
    let ids = |records: &[BuildingRegisterFloorSourceRow]| -> TestResult<Vec<String>> {
        Ok(
            normalize_building_register_floor_silver_rows(&BuildingRegisterFloorSilverRowsInput {
                records,
                source_snapshot_id: "synthetic",
                bronze_object_key: "bronze/source=synthetic/OPN20991231.zip",
                valid_from_utc: parse_utc(FIXTURE_VALID_FROM_UTC)?,
                ingested_at_utc: parse_utc(FIXTURE_INGESTED_AT_UTC)?,
            })?
            .into_iter()
            .map(|row| row.floor_row_id)
            .collect(),
        )
    };
    let together = ids(&[first.clone(), first.clone()])?;
    assert_eq!(ids(&[first])?, together[..1]);
    assert_eq!(ids(&[second])?, together[1..]);
    Ok(())
}

#[test]
fn rejects_floor_rows_without_stable_lineage() -> TestResult {
    let result =
        normalize_building_register_floor_silver_rows(&BuildingRegisterFloorSilverRowsInput {
            records: &[floor_row("", "10", "지하", "1", Some("지1"))],
            source_snapshot_id: "hubgokr-building-register-floor-overview-20260620",
            bronze_object_key:
                "bronze/source=hubgokr__building_register_floor_overview/OPN209912310000000013.zip",
            valid_from_utc: parse_utc(FIXTURE_VALID_FROM_UTC)?,
            ingested_at_utc: parse_utc(FIXTURE_INGESTED_AT_UTC)?,
        });

    assert!(result
        .err()
        .ok_or("empty source_record_id must be rejected")?
        .to_string()
        .contains("source_record_id must be non-empty"));
    Ok(())
}

#[test]
fn parses_hub_bulk_floor_overview_text_line_into_silver_source_row() -> TestResult {
    let line = "SYNTHETIC-FLOOR-0001|SYNTHETIC LOT ADDRESS 0001|SYNTHETIC ROAD ADDRESS 0001||99999|00000|0|0001|0000||||SYNTHETIC-ROAD-CODE-0001|00001|0|1|0||10|지하|1|지하층|11|벽돌구조|합성구조|01001|단독주택|주택|1.00|0|주건축물||20991231";
    let bronze_object_key =
        "bronze/source=hubgokr__building_register_floor_overview/OPN209912310000000013.zip";

    let row = parse_building_register_floor_source_row_from_hub_bulk_text_line(
        &SigunguCrosswalk::identity(),
        line,
        bronze_object_key,
        2,
    )?;

    let said = |value: &str| Some(value.to_owned());
    let expected = BuildingRegisterFloorSourceRow {
        pnu: said("9999900000100010000"),
        facts: BuildingRegisterFloorFacts {
            structure_code_raw: said("11"),
            structure_name_raw: said("벽돌구조"),
            structure_detail_raw: said("합성구조"),
            usage_code_raw: said("01001"),
            usage_name_raw: said("단독주택"),
            usage_detail_raw: said("주택"),
            area_m2_raw: said("1.00"),
            area_excluded_raw: None,
            main_or_annex_name_raw: said("주건축물"),
        },
        ..floor_source_row(
            "bronze/source=hubgokr__building_register_floor_overview/OPN209912310000000013.zip",
            "SYNTHETIC-FLOOR-0001",
            "10",
            "지하",
            "1",
            Some("지하층"),
            Some(2),
        )
    };
    assert_eq!(row, expected);

    // The use and its area are columns of the Silver row itself.
    let rows =
        normalize_building_register_floor_silver_rows(&BuildingRegisterFloorSilverRowsInput {
            records: &[row],
            source_snapshot_id: "hubgokr-building-register-floor-overview-20260620",
            bronze_object_key,
            valid_from_utc: parse_utc(FIXTURE_VALID_FROM_UTC)?,
            ingested_at_utc: parse_utc(FIXTURE_INGESTED_AT_UTC)?,
        })?;
    let line = serde_json::to_value(&rows[0])?;
    assert_eq!(line["pnu"], "9999900000100010000");
    assert_eq!(line["usage_detail_raw"], "주택");
    assert_eq!(line["area_m2"], 1.0);
    assert!(line["area_excluded_raw"].is_null());
    Ok(())
}

#[test]
fn preserves_hub_bulk_floor_rows_with_missing_floor_type_code() -> TestResult {
    let mut fields = vec![""; 35];
    fields[0] = "SYNTHETIC-FLOOR-0001";
    fields[20] = "1";
    fields[21] = "B1";
    let line = fields.join("|");
    let bronze_object_key =
        "bronze/source=hubgokr__building_register_floor_overview/OPN209912310000000013.zip";

    let row = parse_building_register_floor_source_row_from_hub_bulk_text_line(
        &SigunguCrosswalk::identity(),
        &line,
        bronze_object_key,
        35,
    )?;
    let rows =
        normalize_building_register_floor_silver_rows(&BuildingRegisterFloorSilverRowsInput {
            records: &[row],
            source_snapshot_id: "hubgokr-building-register-floor-overview-20260620",
            bronze_object_key,
            valid_from_utc: parse_utc(FIXTURE_VALID_FROM_UTC)?,
            ingested_at_utc: parse_utc(FIXTURE_INGESTED_AT_UTC)?,
        })?;

    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].pnu, None);
    assert_eq!(rows[0].floor_type_code_raw, "");
    assert_eq!(rows[0].floor_kind, "unknown");
    assert_eq!(rows[0].floor_number, Some(1));
    assert_eq!(rows[0].floor_index, None);
    assert_eq!(rows[0].source_line_number, Some(35));
    Ok(())
}

fn floor_row(
    source_record_id: &str,
    floor_type_code_raw: &str,
    floor_type_name_raw: &str,
    floor_number_raw: &str,
    floor_label_raw: Option<&str>,
) -> BuildingRegisterFloorSourceRow {
    BuildingRegisterFloorSourceRow {
        source_record_id: source_record_id.to_owned(),
        mgm_bldrgst_pk: "SYNTHETIC-BUILDING-0001".to_owned(),
        pnu: None,
        floor_type_code_raw: floor_type_code_raw.to_owned(),
        floor_type_name_raw: floor_type_name_raw.to_owned(),
        floor_number_raw: floor_number_raw.to_owned(),
        floor_label_raw: floor_label_raw.map(str::to_owned),
        facts: BuildingRegisterFloorFacts::default(),
        source_line_number: Some(fixture_line_number(source_record_id)),
        key_occurrence: None,
    }
}

fn floor_source_row(
    source_record_id: &str,
    mgm_bldrgst_pk: &str,
    floor_type_code_raw: &str,
    floor_type_name_raw: &str,
    floor_number_raw: &str,
    floor_label_raw: Option<&str>,
    source_line_number: Option<u64>,
) -> BuildingRegisterFloorSourceRow {
    BuildingRegisterFloorSourceRow {
        source_record_id: source_record_id.to_owned(),
        mgm_bldrgst_pk: mgm_bldrgst_pk.to_owned(),
        pnu: None,
        floor_type_code_raw: floor_type_code_raw.to_owned(),
        floor_type_name_raw: floor_type_name_raw.to_owned(),
        floor_number_raw: floor_number_raw.to_owned(),
        floor_label_raw: floor_label_raw.map(str::to_owned),
        facts: BuildingRegisterFloorFacts::default(),
        source_line_number,
        key_occurrence: None,
    }
}

fn parse_utc(raw: &str) -> Result<DateTime<Utc>, chrono::ParseError> {
    Ok(DateTime::parse_from_rfc3339(raw)?.with_timezone(&Utc))
}
