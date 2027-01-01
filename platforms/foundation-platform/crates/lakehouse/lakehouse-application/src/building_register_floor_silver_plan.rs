//! Silver rows of the official building-register floor overview (층별개요).

use chrono::{DateTime, Utc};
use foundation_shared_kernel::pnu::SigunguCrosswalk;
use serde::Serialize;
use thiserror::Error;

use crate::building_register_line::{RegisterFloor, RegisterLine, MGM_BLDRGST_PK_INDEX};
use crate::building_register_row_identity::{
    natural_key_occurrences, natural_row_identity, NaturalKeyRank,
};
use crate::building_register_unit_area_silver_plan::parse_area_m2;
use crate::silver_quality::validate_lineage_part;
use crate::silver_row_json::row_to_jsonl;

/// Column layout of a hub.go.kr 층별개요 (`mart_djy_04`) TXT line (33 columns). Its parcel codes
/// stand four columns before the other registers': it writes no 대장구분 and 대장종류.
const LOT_COLUMNS: [usize; 5] = [4, 5, 6, 7, 8];
const FLOOR_TYPE_CODE_INDEX: usize = 18;
const FLOOR_TYPE_NAME_INDEX: usize = 19;
const FLOOR_NUMBER_INDEX: usize = 20;
const FLOOR_LABEL_INDEX: usize = 21;
/// Up to 면적제외여부, the last of [`BuildingRegisterFloorFacts`].
const MIN_FIELD_COUNT: usize = 32;

/// What a provider row says of its floor beside the floor's place: one use of it, with the area.
/// Each as the source writes it, and absent when it writes nothing.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct BuildingRegisterFloorFacts {
    /// Structure code.
    pub structure_code_raw: Option<String>,
    /// Structure name.
    pub structure_name_raw: Option<String>,
    /// Structure in the register's own words (기타구조).
    pub structure_detail_raw: Option<String>,
    /// Use code (주용도).
    pub usage_code_raw: Option<String>,
    /// Use name.
    pub usage_name_raw: Option<String>,
    /// Use in the register's own words (기타용도).
    pub usage_detail_raw: Option<String>,
    /// Area of this use on the floor, in ㎡.
    pub area_m2_raw: Option<String>,
    /// `1` when the area is left out of the building's total (면적제외여부).
    pub area_excluded_raw: Option<String>,
    /// `주건축물` or `부속건축물`.
    pub main_or_annex_name_raw: Option<String>,
}

impl BuildingRegisterFloorFacts {
    /// Every fact read by `field`, which is given its hub column.
    fn read(field: impl Fn(usize) -> Option<String>) -> Self {
        Self {
            structure_code_raw: field(22),
            structure_name_raw: field(23),
            structure_detail_raw: field(24),
            usage_code_raw: field(25),
            usage_name_raw: field(26),
            usage_detail_raw: field(27),
            area_m2_raw: field(28),
            main_or_annex_name_raw: field(30),
            area_excluded_raw: field(31),
        }
    }
}

/// One 층별개요 line's fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildingRegisterFloorSourceRow {
    /// Stable row-level source lineage id.
    pub source_record_id: String,
    /// Provider building-register management primary key.
    pub mgm_bldrgst_pk: String,
    /// The land the register's codes name; none for a block parcel and a hub placeholder.
    pub pnu: Option<String>,
    /// Raw 층구분 code.
    pub floor_type_code_raw: String,
    /// Raw 층구분 name.
    pub floor_type_name_raw: String,
    /// Raw 층번호.
    pub floor_number_raw: String,
    /// The floor's name as the register writes it (층번호명).
    pub floor_label_raw: Option<String>,
    /// The row's use of the floor.
    pub facts: BuildingRegisterFloorFacts,
    /// 1-based source line number inside the Bronze object when available.
    pub source_line_number: Option<u64>,
    /// Occurrence among the release's rows that share this row's identity, when the caller
    /// ranked a release larger than one batch ([`floor_key_rank`]); `None` ranks within the
    /// batch.
    pub key_occurrence: Option<u32>,
}

/// Input required to normalize building-register floor source rows into Silver rows.
pub struct BuildingRegisterFloorSilverRowsInput<'a> {
    /// Parsed provider source rows ordered by the caller.
    pub records: &'a [BuildingRegisterFloorSourceRow],
    /// Source-snapshot lineage id for this normalization batch.
    pub source_snapshot_id: &'a str,
    /// Bronze object key that carried these source rows.
    pub bronze_object_key: &'a str,
    /// UTC timestamp from which these source facts are valid.
    pub valid_from_utc: DateTime<Utc>,
    /// UTC timestamp when the rows entered the lakehouse flow.
    pub ingested_at_utc: DateTime<Utc>,
}

/// Silver `silver.building_register_floor` row prepared from one source row.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BuildingRegisterFloorSilverRow {
    /// Stable Silver row id: the row's natural key, not its file position.
    pub floor_row_id: String,
    /// Provider building-register management primary key.
    pub mgm_bldrgst_pk: String,
    /// The land the register's codes name; none for a block parcel and a hub placeholder.
    pub pnu: Option<String>,
    /// Raw 층구분 code.
    pub floor_type_code_raw: String,
    /// Raw 층구분 name.
    pub floor_type_name_raw: String,
    /// Raw 층번호.
    pub floor_number_raw: String,
    /// The floor's name as the register writes it (층번호명).
    pub floor_label_raw: Option<String>,
    /// The row's use of the floor.
    #[serde(flatten)]
    pub facts: BuildingRegisterFloorFacts,
    /// `area_m2_raw` as a number; none when it is not one.
    pub area_m2: Option<f64>,
    /// Canonical floor kind wire value.
    pub floor_kind: String,
    /// 층번호 as a number; none where the register writes none.
    pub floor_number: Option<u16>,
    /// Signed floor position: above-ground positive, basement negative.
    pub floor_index: Option<i16>,
    /// `accepted`, as is its reason: the table requires both until the next deployment drops them.
    pub normalization_status: &'static str,
    /// As `normalization_status`.
    pub normalization_reason: &'static str,
    /// Stable row-level source lineage id.
    pub source_record_id: String,
    /// Source-snapshot lineage id.
    pub source_snapshot_id: String,
    /// Bronze object key that carried this source row.
    pub bronze_object_key: String,
    /// 1-based source line number inside the Bronze object when available.
    pub source_line_number: Option<u64>,
    /// UTC timestamp from which this fact is valid.
    #[serde(serialize_with = "crate::silver_row_json::utc_seconds")]
    pub valid_from_utc: DateTime<Utc>,
    /// UTC timestamp until which this fact is valid.
    pub valid_to_utc: Option<DateTime<Utc>>,
    /// UTC timestamp when this row entered the lakehouse flow.
    #[serde(serialize_with = "crate::silver_row_json::utc_seconds")]
    pub ingested_at_utc: DateTime<Utc>,
}

/// Error returned while normalizing building-register floors into Silver rows.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum BuildingRegisterFloorSilverPlanError {
    /// Input data cannot be represented as a Silver building-register floor row.
    #[error("invalid building-register floor Silver input: {0}")]
    InvalidInput(String),
}

/// Parses one hub.go.kr 층별개요 TXT line.
///
/// # Errors
/// Returns `BuildingRegisterFloorSilverPlanError` when lineage is invalid, the line has fewer
/// fields than the official floor columns require, its management key is empty, or a parcel code
/// is malformed.
pub fn parse_building_register_floor_source_row_from_hub_bulk_text_line(
    sigungu_crosswalk: &SigunguCrosswalk,
    line: &str,
    bronze_object_key: &str,
    one_based_line_number: u64,
) -> Result<BuildingRegisterFloorSourceRow, BuildingRegisterFloorSilverPlanError> {
    let fields = RegisterLine::read(
        "building-register floor",
        MIN_FIELD_COUNT,
        LOT_COLUMNS,
        line,
        bronze_object_key,
        one_based_line_number,
    )
    .map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)?;
    let written = |column: usize| Some(fields.text(column)).filter(|text| !text.is_empty());

    Ok(BuildingRegisterFloorSourceRow {
        source_record_id: bronze_object_key.to_owned(),
        mgm_bldrgst_pk: fields.text(MGM_BLDRGST_PK_INDEX),
        pnu: fields
            .pnu(sigungu_crosswalk)
            .map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)?,
        floor_type_code_raw: fields.text(FLOOR_TYPE_CODE_INDEX),
        floor_type_name_raw: fields.text(FLOOR_TYPE_NAME_INDEX),
        floor_number_raw: fields.text(FLOOR_NUMBER_INDEX),
        floor_label_raw: written(FLOOR_LABEL_INDEX),
        facts: BuildingRegisterFloorFacts::read(written),
        source_line_number: Some(one_based_line_number),
        key_occurrence: None,
    })
}

/// The provider's 층별개요 rows have no row key: a floor (`mgm_bldrgst_pk`, 층구분, 층번호) holds
/// one row per use, and Silver keeps the rows apart by occurrence. Two equal rows are two rooms, not
/// one told twice: the title's total area holds both.
const fn floor_identity(record: &BuildingRegisterFloorSourceRow) -> [&str; 3] {
    [
        record.mgm_bldrgst_pk.as_str(),
        record.floor_type_code_raw.as_str(),
        record.floor_number_raw.as_str(),
    ]
}

/// The rank entry of one 층별개요 row, for a caller that ranks a whole release before normalizing
/// it row by row; feed the entries to
/// [`natural_key_occurrences`](crate::building_register_row_identity::natural_key_occurrences)
/// and set each row's `key_occurrence`.
#[must_use]
pub fn floor_key_rank(record: &BuildingRegisterFloorSourceRow, index: u32) -> NaturalKeyRank {
    let facts = &record.facts;
    NaturalKeyRank::new(
        &floor_identity(record),
        &[
            record.floor_type_name_raw.as_str(),
            record.floor_label_raw.as_deref().unwrap_or(""),
            facts.usage_code_raw.as_deref().unwrap_or(""),
            facts.usage_detail_raw.as_deref().unwrap_or(""),
            facts.area_m2_raw.as_deref().unwrap_or(""),
        ],
        index,
    )
}

/// Normalizes building-register floor source rows into Silver rows.
///
/// # Errors
/// Returns `BuildingRegisterFloorSilverPlanError` when required lineage or source identity is
/// empty.
pub fn normalize_building_register_floor_silver_rows(
    input: &BuildingRegisterFloorSilverRowsInput<'_>,
) -> Result<Vec<BuildingRegisterFloorSilverRow>, BuildingRegisterFloorSilverPlanError> {
    let lineage = |label, value: &str| {
        validate_lineage_part(label, value)
            .map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)
    };
    lineage("source_snapshot_id", input.source_snapshot_id)?;
    lineage("bronze_object_key", input.bronze_object_key)?;
    let mut ranks = Vec::with_capacity(input.records.len());
    for (index, record) in input.records.iter().enumerate() {
        lineage("source_record_id", &record.source_record_id)?;
        lineage("mgm_bldrgst_pk", &record.mgm_bldrgst_pk)?;
        let index = u32::try_from(index).map_err(|_| {
            BuildingRegisterFloorSilverPlanError::InvalidInput(
                "floor batch exceeds u32 rows".to_owned(),
            )
        })?;
        ranks.push(floor_key_rank(record, index));
    }
    Ok(input
        .records
        .iter()
        .zip(natural_key_occurrences(ranks))
        .map(|(record, occurrence)| {
            build_silver_row(record, record.key_occurrence.unwrap_or(occurrence), input)
        })
        .collect())
}

fn build_silver_row(
    record: &BuildingRegisterFloorSourceRow,
    occurrence: u32,
    input: &BuildingRegisterFloorSilverRowsInput<'_>,
) -> BuildingRegisterFloorSilverRow {
    let floor = RegisterFloor::read(&record.floor_type_code_raw, &record.floor_number_raw);
    BuildingRegisterFloorSilverRow {
        floor_row_id: natural_row_identity(
            "building-register-floor",
            &floor_identity(record),
            occurrence,
        ),
        mgm_bldrgst_pk: record.mgm_bldrgst_pk.clone(),
        pnu: record.pnu.clone(),
        floor_type_code_raw: record.floor_type_code_raw.clone(),
        floor_type_name_raw: record.floor_type_name_raw.clone(),
        floor_number_raw: record.floor_number_raw.clone(),
        floor_label_raw: record.floor_label_raw.clone(),
        area_m2: record.facts.area_m2_raw.as_deref().and_then(parse_area_m2),
        facts: record.facts.clone(),
        floor_kind: floor.kind.to_owned(),
        floor_number: floor.number,
        floor_index: floor.index,
        normalization_status: "accepted",
        normalization_reason: "accepted",
        source_record_id: record.source_record_id.clone(),
        source_snapshot_id: input.source_snapshot_id.to_owned(),
        bronze_object_key: input.bronze_object_key.to_owned(),
        source_line_number: record.source_line_number,
        valid_from_utc: input.valid_from_utc,
        valid_to_utc: None,
        ingested_at_utc: input.ingested_at_utc,
    }
}

/// Serializes a Silver floor row to one compact JSON line.
///
/// # Errors
/// Returns `BuildingRegisterFloorSilverPlanError` when JSON serialization fails.
pub fn building_register_floor_silver_row_to_jsonl(
    row: &BuildingRegisterFloorSilverRow,
) -> Result<String, BuildingRegisterFloorSilverPlanError> {
    row_to_jsonl(row).map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)
}
