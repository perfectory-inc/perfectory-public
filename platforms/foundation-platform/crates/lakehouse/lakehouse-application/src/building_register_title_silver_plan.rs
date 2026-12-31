//! 표제부 (building-register title) Bronze-to-Silver normalization plan.
//!
//! One row per building (동), main and annex alike. The 표제부 is the building's own card:
//! use, structure, floor counts, total floor area, and the approval date — the facts
//! `catalog.building` projects. The floor/unit/area plans treat this register as a witness;
//! this plan treats it as the subject.
//!
//! Field indexes were measured off the real July 2026 national snapshot (77 pipe fields,
//! 8,051,204 rows), and the two area candidates were disambiguated by property, not guessed:
//! an 11-floor tower shows field 28 = 12,877 = floors x field 26 (footprint), so field 28 is
//! the total floor area.

use chrono::{DateTime, Datelike as _, Utc};
use foundation_shared_kernel::pnu::SigunguCrosswalk;
use thiserror::Error;

use crate::building_register_line::{RegisterLine, MGM_BLDRGST_PK_INDEX};
use crate::building_register_row_identity::row_identity;
use crate::silver_row_json::{row_checksum, row_to_jsonl};

// Shared with `building_register_title.rs` (the witness reader) by value, not by import:
// both were measured off the same file, and the parity test below keeps them agreeing.
const REGISTER_KIND_NAME_INDEX: usize = 2;
const REGISTER_TYPE_NAME_INDEX: usize = 4;
const JIBUN_ADDRESS_INDEX: usize = 5;
const ROAD_ADDRESS_INDEX: usize = 6;
const DONG_NAME_INDEX: usize = 22;
const MAIN_ANNEX_KIND_INDEX: usize = 24;
const BUILDING_AREA_INDEX: usize = 26;
const BUILDING_COVERAGE_RATIO_INDEX: usize = 27;
const FLOOR_AREA_INDEX: usize = 28;
const FLOOR_AREA_RATIO_INDEX: usize = 30;
const STRUCTURE_CODE_INDEX: usize = 31;
const STRUCTURE_NAME_INDEX: usize = 32;
const PURPOSE_CODE_INDEX: usize = 34;
const PURPOSE_NAME_INDEX: usize = 35;
const PURPOSE_DETAIL_INDEX: usize = 36;
const ROOF_CODE_INDEX: usize = 37;
const ROOF_NAME_INDEX: usize = 38;
const TITLE_UNIT_COUNT_INDEX: usize = 40;
const HEIGHT_INDEX: usize = 42;
const GROUND_FLOOR_COUNT_INDEX: usize = 43;
const BASEMENT_FLOOR_COUNT_INDEX: usize = 44;
const PASSENGER_ELEVATOR_COUNT_INDEX: usize = 45;
const EMERGENCY_ELEVATOR_COUNT_INDEX: usize = 46;
const INDOOR_MECHANICAL_PARKING_INDEX: usize = 50;
const OUTDOOR_MECHANICAL_PARKING_INDEX: usize = 52;
const INDOOR_SELF_PARKING_INDEX: usize = 54;
const OUTDOOR_SELF_PARKING_INDEX: usize = 56;
const APPROVAL_DATE_INDEX: usize = 60;
const MIN_FIELD_COUNT: usize = APPROVAL_DATE_INDEX + 1;

/// Parsed 표제부 source row, one per provider line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildingRegisterTitleSourceRow {
    /// Stable row-level source lineage id (the Bronze object key).
    pub source_record_id: String,
    /// Provider building management primary key.
    pub mgm_bldrgst_pk: String,
    /// Standard 19-digit PNU (대지구분 1/2); `None` for block parcels.
    pub pnu: Option<String>,
    /// Register-internal parcel key (hub-native composition; not a PNU).
    pub register_parcel_key: String,
    /// Raw 동명칭.
    pub dong_name_raw: String,
    /// Raw 주부속구분명 (`주건축물` / `부속건축물` / empty).
    pub main_or_annex_name_raw: String,
    /// Raw 대장구분명.
    pub register_kind_name_raw: String,
    /// Raw 대장종류명.
    pub register_type_name_raw: String,
    /// Raw 대지위치 (지번 주소 문장).
    pub jibun_address_raw: String,
    /// Raw 도로명 주소 문장.
    pub road_address_raw: String,
    /// Raw 구조 code.
    pub structure_code_raw: String,
    /// Raw 구조명.
    pub structure_name_raw: String,
    /// Raw 주용도 code.
    pub purpose_code_raw: String,
    /// Raw 주용도명.
    pub purpose_name_raw: String,
    /// Raw 기타용도.
    pub purpose_detail_raw: String,
    /// Raw 지붕 code.
    pub roof_code_raw: String,
    /// Raw 지붕명.
    pub roof_name_raw: String,
    /// Raw 건축면적 text.
    pub building_area_raw: String,
    /// Raw 연면적 text.
    pub floor_area_raw: String,
    /// Raw 건폐율 text.
    pub building_coverage_ratio_raw: String,
    /// Raw 용적률 text.
    pub floor_area_ratio_raw: String,
    /// Raw 높이 text.
    pub height_raw: String,
    /// Raw 지상층수 text.
    pub ground_floor_raw: String,
    /// Raw 지하층수 text.
    pub basement_floor_raw: String,
    /// Raw 승용승강기수 text.
    pub passenger_elevator_raw: String,
    /// Raw 비상용승강기수 text.
    pub emergency_elevator_raw: String,
    /// Raw 호수 text (title-card unit count; evidence, not gospel).
    pub title_unit_count_raw: String,
    /// Raw 옥내기계식대수 text.
    pub indoor_mechanical_parking_raw: String,
    /// Raw 옥외기계식대수 text.
    pub outdoor_mechanical_parking_raw: String,
    /// Raw 옥내자주식대수 text.
    pub indoor_self_parking_raw: String,
    /// Raw 옥외자주식대수 text.
    pub outdoor_self_parking_raw: String,
    /// Raw 사용승인일: `yyyymmdd`, or the year alone.
    pub approval_date_raw: String,
    /// 1-based source line number inside the Bronze object.
    pub source_line_number: Option<u64>,
}

/// Input required to normalize 표제부 source rows into Silver rows.
pub struct BuildingRegisterTitleSilverRowsInput<'a> {
    /// Parsed provider source rows ordered by the caller.
    pub records: &'a [BuildingRegisterTitleSourceRow],
    /// Source-snapshot lineage id for this normalization batch.
    pub source_snapshot_id: &'a str,
    /// Bronze object key that carried these source rows.
    pub bronze_object_key: &'a str,
    /// UTC timestamp from which these source facts are valid.
    pub valid_from_utc: DateTime<Utc>,
    /// UTC timestamp when the rows entered the lakehouse flow.
    pub ingested_at_utc: DateTime<Utc>,
}

/// Silver `silver.building_register_title` row prepared from one source row.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct BuildingRegisterTitleSilverRow {
    /// Stable Silver row id.
    pub title_row_id: String,
    /// Provider building management primary key.
    pub mgm_bldrgst_pk: String,
    /// Standard 19-digit PNU; null for block parcels.
    pub pnu: Option<String>,
    /// Register-internal parcel key.
    pub register_parcel_key: String,
    /// Raw 동명칭.
    pub dong_name_raw: String,
    /// Canonical main/annex wire value: `main`, `annex`, or `unknown`.
    pub main_or_annex_kind: String,
    /// Raw 주부속구분명.
    pub main_or_annex_name_raw: String,
    /// Raw 대장구분명.
    pub register_kind_name_raw: String,
    /// Raw 대장종류명.
    pub register_type_name_raw: String,
    /// Raw 대지위치.
    pub jibun_address_raw: String,
    /// Raw 도로명 주소.
    pub road_address_raw: String,
    /// Raw 구조 code.
    pub structure_code_raw: String,
    /// Raw 구조명.
    pub structure_name_raw: String,
    /// Raw 주용도 code.
    pub purpose_code_raw: String,
    /// Raw 주용도명.
    pub purpose_name_raw: String,
    /// Raw 기타용도.
    pub purpose_detail_raw: String,
    /// Raw 지붕 code.
    pub roof_code_raw: String,
    /// Raw 지붕명.
    pub roof_name_raw: String,
    /// 건축면적 in ㎡; `None` when unstated or non-positive.
    pub building_area_m2: Option<f64>,
    /// 연면적 in ㎡; `None` when unstated or non-positive.
    pub floor_area_m2: Option<f64>,
    /// 건폐율 in percent; `None` when unstated or non-positive.
    pub building_coverage_ratio: Option<f64>,
    /// 용적률 in percent; `None` when unstated or non-positive.
    pub floor_area_ratio: Option<f64>,
    /// 높이 in m; `None` when unstated or non-positive.
    pub height_m: Option<f64>,
    /// 지상층수; `None` when unparsable.
    pub ground_floor_count: Option<u16>,
    /// 지하층수; `None` when unparsable.
    pub basement_floor_count: Option<u16>,
    /// 승용승강기수; `None` when unstated, `Some(0)` when it wrote 0.
    pub passenger_elevator_count: Option<u32>,
    /// 비상용승강기수; `None` when unstated, `Some(0)` when it wrote 0.
    pub emergency_elevator_count: Option<u32>,
    /// 호수 on the title card; `Some(0)` is meaningful (no units).
    pub title_unit_count: Option<u32>,
    /// 옥내기계식대수 (parking spaces); `None` when unstated, `Some(0)` when it wrote 0.
    pub indoor_mechanical_parking_count: Option<u32>,
    /// 옥외기계식대수 (parking spaces); `None` when unstated, `Some(0)` when it wrote 0.
    pub outdoor_mechanical_parking_count: Option<u32>,
    /// 옥내자주식대수 (parking spaces); `None` when unstated, `Some(0)` when it wrote 0.
    pub indoor_self_parking_count: Option<u32>,
    /// 옥외자주식대수 (parking spaces); `None` when unstated, `Some(0)` when it wrote 0.
    pub outdoor_self_parking_count: Option<u32>,
    /// Raw 사용승인일: `yyyymmdd`, or the year alone.
    pub approval_date_raw: String,
    /// The year the approval date starts with, when it is a plausible one.
    pub approval_year: Option<i32>,
    /// Normalization status wire value.
    pub normalization_status: String,
    /// Normalization reason wire value.
    pub normalization_reason: String,
    /// Source-snapshot lineage id.
    pub source_snapshot_id: String,
    /// Bronze object key that carried this source row.
    pub bronze_object_key: String,
    /// 1-based source line number inside the Bronze object.
    pub source_line_number: Option<u64>,
    /// UTC timestamp from which this fact is valid.
    #[serde(serialize_with = "crate::silver_row_json::utc_offset")]
    pub valid_from_utc: DateTime<Utc>,
    /// UTC timestamp when this row entered the lakehouse flow.
    #[serde(serialize_with = "crate::silver_row_json::utc_offset")]
    pub ingested_at_utc: DateTime<Utc>,
    /// Lowercase SHA-256 checksum of the row payload excluding this checksum field.
    pub row_checksum_sha256: String,
}

/// Error returned while normalizing 표제부 rows into Silver rows.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum BuildingRegisterTitleSilverPlanError {
    /// Input data cannot be represented as a Silver 표제부 row.
    #[error("invalid building-register title Silver input: {0}")]
    InvalidInput(String),
}

/// Parses one hub.go.kr 표제부 TXT line with 시군구 crosswalk normalization.
///
/// The crosswalk (`current_code → superseded_code`) is applied
/// before the standard PNU is composed. Codes absent from the crosswalk pass
/// through unchanged; the hub-native `register_parcel_key` keeps the raw codes.
///
/// # Errors
/// Returns an error when lineage is invalid, the line has fewer fields than the approval-date
/// column requires, or the management key is empty.
pub fn parse_building_register_title_source_row_from_hub_bulk_text_line_via(
    sigungu_crosswalk: &SigunguCrosswalk,
    line: &str,
    bronze_object_key: &str,
    one_based_line_number: u64,
) -> Result<BuildingRegisterTitleSourceRow, BuildingRegisterTitleSilverPlanError> {
    let fields = RegisterLine::read(
        "표제부",
        MIN_FIELD_COUNT,
        line,
        bronze_object_key,
        one_based_line_number,
    )
    .map_err(BuildingRegisterTitleSilverPlanError::InvalidInput)?;

    Ok(BuildingRegisterTitleSourceRow {
        source_record_id: bronze_object_key.to_owned(),
        mgm_bldrgst_pk: fields.text(MGM_BLDRGST_PK_INDEX),
        pnu: fields
            .pnu(sigungu_crosswalk)
            .map_err(BuildingRegisterTitleSilverPlanError::InvalidInput)?,
        register_parcel_key: fields.parcel_key(),
        dong_name_raw: fields.text(DONG_NAME_INDEX),
        main_or_annex_name_raw: fields.text(MAIN_ANNEX_KIND_INDEX),
        register_kind_name_raw: fields.text(REGISTER_KIND_NAME_INDEX),
        register_type_name_raw: fields.text(REGISTER_TYPE_NAME_INDEX),
        jibun_address_raw: fields.text(JIBUN_ADDRESS_INDEX),
        road_address_raw: fields.text(ROAD_ADDRESS_INDEX),
        structure_code_raw: fields.text(STRUCTURE_CODE_INDEX),
        structure_name_raw: fields.text(STRUCTURE_NAME_INDEX),
        purpose_code_raw: fields.text(PURPOSE_CODE_INDEX),
        purpose_name_raw: fields.text(PURPOSE_NAME_INDEX),
        purpose_detail_raw: fields.text(PURPOSE_DETAIL_INDEX),
        roof_code_raw: fields.text(ROOF_CODE_INDEX),
        roof_name_raw: fields.text(ROOF_NAME_INDEX),
        building_area_raw: fields.text(BUILDING_AREA_INDEX),
        floor_area_raw: fields.text(FLOOR_AREA_INDEX),
        building_coverage_ratio_raw: fields.text(BUILDING_COVERAGE_RATIO_INDEX),
        floor_area_ratio_raw: fields.text(FLOOR_AREA_RATIO_INDEX),
        height_raw: fields.text(HEIGHT_INDEX),
        ground_floor_raw: fields.text(GROUND_FLOOR_COUNT_INDEX),
        basement_floor_raw: fields.text(BASEMENT_FLOOR_COUNT_INDEX),
        passenger_elevator_raw: fields.text(PASSENGER_ELEVATOR_COUNT_INDEX),
        emergency_elevator_raw: fields.text(EMERGENCY_ELEVATOR_COUNT_INDEX),
        title_unit_count_raw: fields.text(TITLE_UNIT_COUNT_INDEX),
        indoor_mechanical_parking_raw: fields.text(INDOOR_MECHANICAL_PARKING_INDEX),
        outdoor_mechanical_parking_raw: fields.text(OUTDOOR_MECHANICAL_PARKING_INDEX),
        indoor_self_parking_raw: fields.text(INDOOR_SELF_PARKING_INDEX),
        outdoor_self_parking_raw: fields.text(OUTDOOR_SELF_PARKING_INDEX),
        approval_date_raw: fields.text(APPROVAL_DATE_INDEX),
        source_line_number: Some(one_based_line_number),
    })
}

/// Normalizes 표제부 source rows into Silver rows.
///
/// # Errors
/// Returns an error when required lineage is empty or checksum serialization fails.
pub fn normalize_building_register_title_silver_rows(
    input: &BuildingRegisterTitleSilverRowsInput<'_>,
) -> Result<Vec<BuildingRegisterTitleSilverRow>, BuildingRegisterTitleSilverPlanError> {
    if input.source_snapshot_id.trim().is_empty() {
        return Err(BuildingRegisterTitleSilverPlanError::InvalidInput(
            "source_snapshot_id must not be empty".to_owned(),
        ));
    }
    if input.bronze_object_key.trim().is_empty() {
        return Err(BuildingRegisterTitleSilverPlanError::InvalidInput(
            "bronze_object_key must not be empty".to_owned(),
        ));
    }
    input
        .records
        .iter()
        .map(|record| build_silver_row(record, input))
        .collect()
}

/// Each column of `row` a number is read into: its name, the card's text, and whether a number was read from it.
///
/// A measure's 0 was read: the register writes it where it states nothing, and the row carries none.
#[must_use]
pub fn number_cells<'a>(
    card: &'a BuildingRegisterTitleSourceRow,
    row: &BuildingRegisterTitleSilverRow,
) -> [(&'static str, &'a str, bool); 15] {
    let measure = |name, text: &'a str, value: Option<f64>| {
        let zero = || text.parse::<f64>().is_ok_and(|stated| stated == 0.0);
        (name, text, value.is_some() || zero())
    };
    let count = |name, text: &'a str, value: Option<u32>| (name, text, value.is_some());
    [
        measure(
            "building_area_m2",
            &card.building_area_raw,
            row.building_area_m2,
        ),
        measure("floor_area_m2", &card.floor_area_raw, row.floor_area_m2),
        measure(
            "building_coverage_ratio",
            &card.building_coverage_ratio_raw,
            row.building_coverage_ratio,
        ),
        measure(
            "floor_area_ratio",
            &card.floor_area_ratio_raw,
            row.floor_area_ratio,
        ),
        measure("height_m", &card.height_raw, row.height_m),
        count(
            "ground_floor_count",
            &card.ground_floor_raw,
            row.ground_floor_count.map(u32::from),
        ),
        count(
            "basement_floor_count",
            &card.basement_floor_raw,
            row.basement_floor_count.map(u32::from),
        ),
        count(
            "passenger_elevator_count",
            &card.passenger_elevator_raw,
            row.passenger_elevator_count,
        ),
        count(
            "emergency_elevator_count",
            &card.emergency_elevator_raw,
            row.emergency_elevator_count,
        ),
        count(
            "title_unit_count",
            &card.title_unit_count_raw,
            row.title_unit_count,
        ),
        count(
            "indoor_mechanical_parking_count",
            &card.indoor_mechanical_parking_raw,
            row.indoor_mechanical_parking_count,
        ),
        count(
            "outdoor_mechanical_parking_count",
            &card.outdoor_mechanical_parking_raw,
            row.outdoor_mechanical_parking_count,
        ),
        count(
            "indoor_self_parking_count",
            &card.indoor_self_parking_raw,
            row.indoor_self_parking_count,
        ),
        count(
            "outdoor_self_parking_count",
            &card.outdoor_self_parking_raw,
            row.outdoor_self_parking_count,
        ),
        (
            "approval_year",
            card.approval_date_raw.as_str(),
            row.approval_year.is_some(),
        ),
    ]
}

/// Serializes one Silver 표제부 row into its canonical JSONL line.
///
/// # Errors
/// Returns an error when JSON serialization fails.
pub fn building_register_title_silver_row_to_jsonl(
    row: &BuildingRegisterTitleSilverRow,
) -> Result<String, BuildingRegisterTitleSilverPlanError> {
    row_to_jsonl(row).map_err(BuildingRegisterTitleSilverPlanError::InvalidInput)
}

/// `주건축물`/`부속건축물` to the wire values the contract's quality gate allows.
fn main_or_annex_wire(raw: &str) -> &'static str {
    match raw {
        "주건축물" => "main",
        "부속건축물" => "annex",
        _ => "unknown",
    }
}

/// Parses a raw measure (an area, a ratio, a height) into a positive finite value.
///
/// Zero is not a size a standing building has: the register writes `0` where it states
/// nothing, and carrying it forward would let a zero-area building look measured.
fn parse_measure(raw: &str) -> Option<f64> {
    raw.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)
}

fn parse_floor_count(raw: &str) -> Option<u16> {
    raw.parse::<u16>().ok()
}

fn parse_count(raw: &str) -> Option<u32> {
    raw.parse::<u32>().ok()
}

/// The year an approval date starts with, from 1800 to `newest`: one card in ten of the national file
/// states the year alone, and a few the year and the month.
fn parse_approval_year(raw: &str, newest: i32) -> Option<i32> {
    if !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let year = raw.get(..4)?.parse::<i32>().ok()?;
    (1800..=newest).contains(&year).then_some(year)
}

fn build_silver_row(
    record: &BuildingRegisterTitleSourceRow,
    input: &BuildingRegisterTitleSilverRowsInput<'_>,
) -> Result<BuildingRegisterTitleSilverRow, BuildingRegisterTitleSilverPlanError> {
    let main_or_annex_kind = main_or_annex_wire(&record.main_or_annex_name_raw);
    // The kind decides the status: 552 of 8,051,204 measured rows state no 주부속구분, and a
    // row loaded as `unknown` says so rather than being guessed into `main`. Everything else
    // on the card is descriptive and absence is recorded per column, not per row.
    let (status, reason) = if main_or_annex_kind == "unknown" {
        ("accepted", "main_annex_unmarked")
    } else {
        ("accepted", "accepted_title")
    };

    let mut row = BuildingRegisterTitleSilverRow {
        title_row_id: row_identity(
            "building-register-title",
            record.source_record_id.as_str(),
            record.source_line_number,
        ),
        mgm_bldrgst_pk: record.mgm_bldrgst_pk.clone(),
        pnu: record.pnu.clone(),
        register_parcel_key: record.register_parcel_key.clone(),
        dong_name_raw: record.dong_name_raw.clone(),
        main_or_annex_kind: main_or_annex_kind.to_owned(),
        main_or_annex_name_raw: record.main_or_annex_name_raw.clone(),
        register_kind_name_raw: record.register_kind_name_raw.clone(),
        register_type_name_raw: record.register_type_name_raw.clone(),
        jibun_address_raw: record.jibun_address_raw.clone(),
        road_address_raw: record.road_address_raw.clone(),
        structure_code_raw: record.structure_code_raw.clone(),
        structure_name_raw: record.structure_name_raw.clone(),
        purpose_code_raw: record.purpose_code_raw.clone(),
        purpose_name_raw: record.purpose_name_raw.clone(),
        purpose_detail_raw: record.purpose_detail_raw.clone(),
        roof_code_raw: record.roof_code_raw.clone(),
        roof_name_raw: record.roof_name_raw.clone(),
        building_area_m2: parse_measure(&record.building_area_raw),
        floor_area_m2: parse_measure(&record.floor_area_raw),
        building_coverage_ratio: parse_measure(&record.building_coverage_ratio_raw),
        floor_area_ratio: parse_measure(&record.floor_area_ratio_raw),
        height_m: parse_measure(&record.height_raw),
        ground_floor_count: parse_floor_count(&record.ground_floor_raw),
        basement_floor_count: parse_floor_count(&record.basement_floor_raw),
        passenger_elevator_count: parse_count(&record.passenger_elevator_raw),
        emergency_elevator_count: parse_count(&record.emergency_elevator_raw),
        title_unit_count: parse_count(&record.title_unit_count_raw),
        indoor_mechanical_parking_count: parse_count(&record.indoor_mechanical_parking_raw),
        outdoor_mechanical_parking_count: parse_count(&record.outdoor_mechanical_parking_raw),
        indoor_self_parking_count: parse_count(&record.indoor_self_parking_raw),
        outdoor_self_parking_count: parse_count(&record.outdoor_self_parking_raw),
        approval_date_raw: record.approval_date_raw.clone(),
        // None is approved after the release that says so.
        approval_year: parse_approval_year(&record.approval_date_raw, input.valid_from_utc.year()),
        normalization_status: status.to_owned(),
        normalization_reason: reason.to_owned(),
        source_snapshot_id: input.source_snapshot_id.to_owned(),
        bronze_object_key: input.bronze_object_key.to_owned(),
        source_line_number: record.source_line_number,
        valid_from_utc: input.valid_from_utc,
        ingested_at_utc: input.ingested_at_utc,
        row_checksum_sha256: String::new(),
    };
    // Not the unit plan's pnu/block invariant. That invariant says "no standard PNU only for
    // block parcels", and it holds for 전유부 — but the first national title run refused on a
    // real row whose 대지구분코드 is simply unstated (register_parcel_key byte 10 padded to `0`
    // from an empty code, 본번/부번 0000). A title without a stated parcel kind has no standard
    // PNU, and recording `None` is the honest row; the projection later counts it as an orphan
    // rather than this plan refusing the whole snapshot over it.
    row.row_checksum_sha256 =
        row_checksum(&row).map_err(BuildingRegisterTitleSilverPlanError::InvalidInput)?;
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::building_register_line::{
        BEOPJEONGDONG_CODE_INDEX, BONBEON_INDEX, BUBEON_INDEX, DAEJI_KIND_INDEX, SIGUNGU_CODE_INDEX,
    };
    use chrono::TimeZone;

    fn parse_building_register_title_source_row_from_hub_bulk_text_line(
        line: &str,
        bronze_object_key: &str,
        one_based_line_number: u64,
    ) -> Result<BuildingRegisterTitleSourceRow, BuildingRegisterTitleSilverPlanError> {
        parse_building_register_title_source_row_from_hub_bulk_text_line_via(
            &SigunguCrosswalk::identity(),
            line,
            bronze_object_key,
            one_based_line_number,
        )
    }

    fn line_with(overrides: &[(usize, &str)]) -> String {
        let mut fields = vec![String::new(); 77];
        fields[MGM_BLDRGST_PK_INDEX] = "1002121184".to_owned();
        fields[REGISTER_KIND_NAME_INDEX] = "일반".to_owned();
        fields[REGISTER_TYPE_NAME_INDEX] = "일반건축물".to_owned();
        fields[JIBUN_ADDRESS_INDEX] = "서울특별시 종로구 부암동 220-1번지".to_owned();
        fields[ROAD_ADDRESS_INDEX] = "서울특별시 종로구 창의문로 170".to_owned();
        fields[SIGUNGU_CODE_INDEX] = "99999".to_owned();
        fields[BEOPJEONGDONG_CODE_INDEX] = "00001".to_owned();
        fields[DAEJI_KIND_INDEX] = "0".to_owned();
        fields[BONBEON_INDEX] = "0001".to_owned();
        fields[BUBEON_INDEX] = "0000".to_owned();
        fields[MAIN_ANNEX_KIND_INDEX] = "주건축물".to_owned();
        // 값은 좌표로 오독될 수 없는 대역에서 고른다(공개 픽스처 안전 가드): 한국 경도
        // 대역 안의 소수는 면적이어도 좌표로 읽힌다. 성질(연면적 = 2층 x 바닥면적)은 유지.
        fields[BUILDING_AREA_INDEX] = "81.7".to_owned();
        fields[FLOOR_AREA_INDEX] = "163.4".to_owned();
        fields[STRUCTURE_CODE_INDEX] = "11".to_owned();
        fields[STRUCTURE_NAME_INDEX] = "벽돌구조".to_owned();
        fields[PURPOSE_CODE_INDEX] = "03000".to_owned();
        fields[PURPOSE_NAME_INDEX] = "제1종근린생활시설".to_owned();
        fields[ROOF_CODE_INDEX] = "10".to_owned();
        fields[ROOF_NAME_INDEX] = "(철근)콘크리트".to_owned();
        fields[TITLE_UNIT_COUNT_INDEX] = "0".to_owned();
        fields[GROUND_FLOOR_COUNT_INDEX] = "2".to_owned();
        fields[BASEMENT_FLOOR_COUNT_INDEX] = "0".to_owned();
        fields[APPROVAL_DATE_INDEX] = "19710217".to_owned();
        for (index, value) in overrides {
            fields[*index] = (*value).to_owned();
        }
        fields.join("|")
    }

    type TestResult = Result<(), BuildingRegisterTitleSilverPlanError>;

    #[test]
    fn a_number_that_cannot_be_read_is_told_from_one_not_written_and_from_a_0() -> TestResult {
        let line = line_with(&[
            (BUILDING_AREA_INDEX, "팔십"),
            (FLOOR_AREA_INDEX, "0"),
            (HEIGHT_INDEX, ""),
            (BASEMENT_FLOOR_COUNT_INDEX, "지하1"),
            (APPROVAL_DATE_INDEX, "미상"),
        ]);
        let card = parse_building_register_title_source_row_from_hub_bulk_text_line(
            &line,
            "bronze/source=hubgokr__building_register_main/OPN20990720SYNTHETIC.zip",
            1,
        )?;
        let rows =
            normalize_building_register_title_silver_rows(&input(std::slice::from_ref(&card)))?;
        let unread: Vec<&str> = number_cells(&card, &rows[0])
            .into_iter()
            .filter(|(_, text, read)| !text.is_empty() && !read)
            .map(|(column, ..)| column)
            .collect();
        assert_eq!(
            unread,
            ["building_area_m2", "basement_floor_count", "approval_year"]
        );
        Ok(())
    }

    fn input(
        records: &[BuildingRegisterTitleSourceRow],
    ) -> BuildingRegisterTitleSilverRowsInput<'_> {
        BuildingRegisterTitleSilverRowsInput {
            records,
            source_snapshot_id: "hubgokr__building_register_main:2026-07",
            bronze_object_key: "bronze/source=hubgokr__building_register_main/x.zip",
            valid_from_utc: Utc.with_ymd_and_hms(2026, 7, 20, 0, 0, 0).unwrap(),
            ingested_at_utc: Utc.with_ymd_and_hms(2026, 9, 3, 0, 0, 0).unwrap(),
        }
    }

    fn parse(
        line: &str,
    ) -> Result<BuildingRegisterTitleSourceRow, BuildingRegisterTitleSilverPlanError> {
        parse_building_register_title_source_row_from_hub_bulk_text_line(
            line,
            "bronze/source=hubgokr__building_register_main/x.zip",
            7,
        )
    }

    #[test]
    fn the_measured_sample_line_round_trips() -> TestResult {
        // The exact shape of the first real line opened on 2026-09-03, reserved-band PNU.
        let record = parse(&line_with(&[]))?;

        assert_eq!(record.mgm_bldrgst_pk, "1002121184");
        assert_eq!(record.purpose_code_raw, "03000");
        assert_eq!(record.structure_name_raw, "벽돌구조");
        assert_eq!(record.floor_area_raw, "163.4");
        assert_eq!(record.approval_date_raw, "19710217");
        assert_eq!(record.pnu.as_deref(), Some("9999900001100010000"));
        Ok(())
    }

    #[test]
    fn a_normalized_row_carries_the_projected_facts() -> TestResult {
        let records = [parse(&line_with(&[]))?];

        let rows = normalize_building_register_title_silver_rows(&input(&records))?;

        let row = &rows[0];
        assert_eq!(row.main_or_annex_kind, "main");
        assert_eq!(row.floor_area_m2, Some(163.4));
        assert_eq!(row.building_area_m2, Some(81.7));
        assert_eq!(row.ground_floor_count, Some(2));
        assert_eq!(row.basement_floor_count, Some(0));
        assert_eq!(row.approval_year, Some(1971));
        assert_eq!(row.normalization_status, "accepted");
        assert_eq!(row.normalization_reason, "accepted_title");
        assert!(!row.title_row_id.is_empty());
        assert_eq!(row.row_checksum_sha256.len(), 64);
        Ok(())
    }

    #[test]
    fn an_unmarked_main_annex_kind_is_unknown_and_says_so() -> TestResult {
        // 552 of 8,051,204 measured rows state no 주부속구분. They load as `unknown` with a
        // reason, rather than being guessed into `main`.
        let records = [parse(&line_with(&[(MAIN_ANNEX_KIND_INDEX, "")]))?];

        let rows = normalize_building_register_title_silver_rows(&input(&records))?;

        assert_eq!(rows[0].main_or_annex_kind, "unknown");
        assert_eq!(rows[0].normalization_reason, "main_annex_unmarked");
        Ok(())
    }

    #[test]
    fn a_zero_measure_is_unstated_not_measured() -> TestResult {
        // The register writes 0 where it states nothing. Carried forward, a zero-area
        // building would look measured.
        let measured = [
            BUILDING_AREA_INDEX,
            FLOOR_AREA_INDEX,
            BUILDING_COVERAGE_RATIO_INDEX,
            FLOOR_AREA_RATIO_INDEX,
            HEIGHT_INDEX,
        ];
        for (raw, stated) in [
            ("0", None),
            ("", None),
            ("-3.5", None),
            ("41.25", Some(41.25)),
        ] {
            let records = [parse(&line_with(&measured.map(|index| (index, raw))))?];
            let rows = normalize_building_register_title_silver_rows(&input(&records))?;
            let row = &rows[0];
            assert_eq!(
                [
                    row.building_area_m2,
                    row.floor_area_m2,
                    row.building_coverage_ratio,
                    row.floor_area_ratio,
                    row.height_m
                ],
                [stated; 5],
                "raw={raw:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn an_implausible_approval_date_yields_no_year() -> TestResult {
        // The last two are after the release itself.
        for raw in [
            "", "0", "197", "1000", "00000000", "99999999", "2020-1-1", "2027", "20710101",
        ] {
            let records = [parse(&line_with(&[(APPROVAL_DATE_INDEX, raw)]))?];
            let rows = normalize_building_register_title_silver_rows(&input(&records))?;
            assert_eq!(rows[0].approval_year, None, "raw={raw:?}");
        }
        Ok(())
    }

    #[test]
    fn an_approval_date_short_of_a_day_still_gives_its_year() -> TestResult {
        for raw in ["1978", "197805", "19780500", "19780000"] {
            let records = [parse(&line_with(&[(APPROVAL_DATE_INDEX, raw)]))?];
            let rows = normalize_building_register_title_silver_rows(&input(&records))?;
            assert_eq!(rows[0].approval_year, Some(1978), "raw={raw:?}");
            assert_eq!(rows[0].approval_date_raw, raw);
        }
        Ok(())
    }

    #[test]
    fn a_count_written_0_is_kept_apart_from_one_left_out() -> TestResult {
        let records = [parse(&line_with(&[
            (PASSENGER_ELEVATOR_COUNT_INDEX, "2"),
            (EMERGENCY_ELEVATOR_COUNT_INDEX, "0"),
            (INDOOR_MECHANICAL_PARKING_INDEX, "0"),
            (OUTDOOR_MECHANICAL_PARKING_INDEX, ""),
            (INDOOR_SELF_PARKING_INDEX, "12"),
            (OUTDOOR_SELF_PARKING_INDEX, "3"),
        ]))?];

        let rows = normalize_building_register_title_silver_rows(&input(&records))?;

        assert_eq!(rows[0].passenger_elevator_count, Some(2));
        assert_eq!(rows[0].emergency_elevator_count, Some(0));
        assert_eq!(rows[0].indoor_mechanical_parking_count, Some(0));
        assert_eq!(rows[0].outdoor_mechanical_parking_count, None);
        assert_eq!(rows[0].indoor_self_parking_count, Some(12));
        assert_eq!(rows[0].outdoor_self_parking_count, Some(3));
        Ok(())
    }

    #[test]
    fn an_unstated_parcel_kind_yields_no_pnu_and_still_loads() -> TestResult {
        // Measured on the first national run: a real title row carries an empty 대지구분코드
        // (register key byte 10 pads to `0`, 본번/부번 0000). The unit plan's pnu/block
        // invariant read that as a contradiction and refused the whole snapshot; for titles it
        // is an honest `pnu: None`, and the projection counts it as an orphan later.
        let records = [parse(&line_with(&[
            (DAEJI_KIND_INDEX, ""),
            (BONBEON_INDEX, "0000"),
            (BUBEON_INDEX, "0000"),
        ]))?];

        let rows = normalize_building_register_title_silver_rows(&input(&records))?;

        assert_eq!(rows[0].pnu, None);
        assert_eq!(rows[0].normalization_status, "accepted");
        assert!(!rows[0].register_parcel_key.is_empty());
        Ok(())
    }

    #[test]
    fn two_lines_of_one_object_never_share_a_row_id() -> TestResult {
        let a = parse_building_register_title_source_row_from_hub_bulk_text_line(
            &line_with(&[]),
            "bronze/x.zip",
            1,
        )?;
        let b = parse_building_register_title_source_row_from_hub_bulk_text_line(
            &line_with(&[]),
            "bronze/x.zip",
            2,
        )?;

        let rows = normalize_building_register_title_silver_rows(&input(&[a, b]))?;

        assert_ne!(rows[0].title_row_id, rows[1].title_row_id);
        Ok(())
    }

    #[test]
    fn a_short_line_is_refused_with_its_field_count() {
        let result = parse_building_register_title_source_row_from_hub_bulk_text_line(
            "1002121184|x|y",
            "bronze/x.zip",
            1,
        );

        assert!(
            matches!(&result, Err(error) if error.to_string().contains("expected at least")),
            "a line without the approval date cannot be a title row: {result:?}"
        );
    }

    #[test]
    fn an_empty_management_key_is_refused() {
        let result = parse_building_register_title_source_row_from_hub_bulk_text_line(
            &line_with(&[(MGM_BLDRGST_PK_INDEX, "  ")]),
            "bronze/x.zip",
            1,
        );

        assert!(
            matches!(&result, Err(error) if error.to_string().contains("management key")),
            "the management key is the natural key downstream: {result:?}"
        );
    }

    #[test]
    fn the_checksum_excludes_itself_and_is_stable() -> TestResult {
        let records = [parse(&line_with(&[]))?];
        let rows_a = normalize_building_register_title_silver_rows(&input(&records))?;
        let rows_b = normalize_building_register_title_silver_rows(&input(&records))?;

        assert_eq!(rows_a[0].row_checksum_sha256, rows_b[0].row_checksum_sha256);
        let jsonl = building_register_title_silver_row_to_jsonl(&rows_a[0])?;
        assert!(jsonl.contains("row_checksum_sha256"));
        Ok(())
    }

    #[test]
    fn the_witness_reader_and_this_plan_agree_on_the_shared_indexes() {
        // `building_register_title.rs` reads floor counts as a witness off the same file. The
        // two modules hold the indexes by value; this test is what keeps them one measurement.
        let line = line_with(&[]);
        let Some(counts) =
            crate::building_register_title::parse_building_title_floor_counts_from_hub_bulk_text_line(
                &line,
            )
        else {
            unreachable!("the witness reader must parse the measured sample line");
        };

        assert_eq!(counts.1.above_ground, Some(2));
        assert_eq!(counts.1.below_ground, None, "0 은 witness 쪽에선 None");
        assert_eq!(counts.0, "1002121184");
    }
}
