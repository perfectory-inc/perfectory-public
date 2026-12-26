//! Silver handoff helpers for official building-register floor rows.

use crate::building_register_row_identity::{
    natural_key_occurrences, natural_row_identity, NaturalKeyRank,
};
use std::collections::{BTreeMap, HashMap};

mod columns;
mod hub_bulk;
mod public_data;

use chrono::{DateTime, Utc};
use foundation_normalization_domain::{
    building_register_floor_evidence_numbers, building_register_floor_label_is_attic,
    normalize_building_register_floor, resolve_building_floors, BuildingFloorCounts,
    FloorRowEvidence, NormalizedBuildingRegisterFloor, RawBuildingRegisterFloor,
};
use foundation_shared_kernel::Sha256Hex;
use lakehouse_domain::SILVER_BUILDING_REGISTER_FLOORS;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use thiserror::Error;

use crate::building_register_unit_area_silver_plan::parse_area_m2;
use crate::silver_quality::{
    column_names, increment_metric, record_required_string_quality, required_quality_metrics,
    validate_lineage_part,
};
use crate::silver_row_json::{row_checksum, row_to_jsonl};
use columns::building_register_floor_transport_columns;
pub use hub_bulk::parse_building_register_floor_source_row_from_hub_bulk_text_line;
pub use public_data::parse_building_register_floor_source_rows_from_public_data_json;

/// Bronze JSON object input for data.go.kr building-register floor normalization.
pub struct PublicDataBuildingRegisterFloorBronzeJsonInput<'a> {
    /// Raw Bronze JSON bytes exactly as fetched from data.go.kr.
    pub raw_payload: &'a [u8],
    /// Source-snapshot lineage id for this normalization batch.
    pub source_snapshot_id: &'a str,
    /// Bronze object key that carried these source rows.
    pub bronze_object_key: &'a str,
    /// UTC timestamp from which these source facts are valid.
    pub valid_from_utc: DateTime<Utc>,
    /// UTC timestamp when the rows entered the lakehouse flow.
    pub ingested_at_utc: DateTime<Utc>,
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

/// What a provider row says of its floor beside the floor's place: one use of it, with the area.
/// Each as the source writes it, and absent when it writes nothing.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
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
    /// Every fact read by `field`, which is given its hub column and its `OpenAPI` name.
    pub(crate) fn read<E>(
        mut field: impl FnMut(usize, &'static str) -> Result<Option<String>, E>,
    ) -> Result<Self, E> {
        Ok(Self {
            structure_code_raw: field(22, "strctCd")?,
            structure_name_raw: field(23, "strctCdNm")?,
            structure_detail_raw: field(24, "etcStrct")?,
            usage_code_raw: field(25, "mainPurpsCd")?,
            usage_name_raw: field(26, "mainPurpsCdNm")?,
            usage_detail_raw: field(27, "etcPurps")?,
            area_m2_raw: field(28, "area")?,
            main_or_annex_name_raw: field(30, "mainAtchGbCdNm")?,
            area_excluded_raw: field(31, "areaExctYn")?,
        })
    }
}

/// Parsed source-side floor fields before deterministic normalization.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BuildingRegisterFloorSourceRow {
    /// Stable row-level source lineage id.
    pub source_record_id: String,
    /// Provider building-register management primary key.
    pub mgm_bldrgst_pk: String,
    /// Raw provider floor-kind code.
    pub floor_type_code_raw: String,
    /// Raw provider floor-kind name.
    pub floor_type_name_raw: String,
    /// Raw provider floor-number field.
    pub floor_number_raw: String,
    /// Raw provider floor label when present in the source dataset.
    pub floor_label_raw: Option<String>,
    /// The row's use of the floor.
    pub facts: BuildingRegisterFloorFacts,
    /// 1-based source line number inside the Bronze object when available.
    pub source_line_number: Option<u64>,
}

/// Silver `silver.building_register_floor` row prepared from one source row.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BuildingRegisterFloorSilverRow {
    /// Stable Silver row id: the row's natural key, not its file position.
    pub floor_row_id: String,
    /// Provider building-register management primary key.
    pub mgm_bldrgst_pk: String,
    /// Raw provider floor-kind code.
    pub floor_type_code_raw: String,
    /// Raw provider floor-kind name.
    pub floor_type_name_raw: String,
    /// Raw provider floor-number field.
    pub floor_number_raw: String,
    /// Raw provider floor label when present in the source dataset.
    pub floor_label_raw: Option<String>,
    /// The row's use of the floor.
    #[serde(flatten)]
    pub facts: BuildingRegisterFloorFacts,
    /// `area_m2_raw` as a number; none when it is not one.
    pub area_m2: Option<f64>,
    /// Canonical floor-kind wire value.
    pub floor_kind: String,
    /// Canonical floor number when deterministic normalization accepted one.
    pub floor_number: Option<u16>,
    /// Signed floor position: above-ground positive, basement negative.
    pub floor_index: Option<i16>,
    /// Korean display label derived from deterministic rules.
    pub floor_display_ko: Option<String>,
    /// Normalization status wire value.
    pub normalization_status: String,
    /// Normalization reason wire value.
    pub normalization_reason: String,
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
    /// Lowercase SHA-256 checksum of the row payload excluding this checksum field.
    pub row_checksum_sha256: String,
}

/// Writer-neutral JSONL handoff for `silver.building_register_floor`.
///
/// This is transient transport for writers and tests. The canonical lakehouse table storage remains
/// the `LakehouseTableContract` physical format, currently `Parquet`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildingRegisterFloorSilverHandoff {
    /// Static lakehouse contract table name.
    pub contract_table_name: &'static str,
    /// Target table columns in static contract order.
    pub table_columns: Vec<String>,
    /// JSONL transport columns in stable writer input order.
    pub transport_columns: Vec<String>,
    /// Newline-delimited JSON records for a downstream writer, not final lakehouse storage.
    pub jsonl: String,
    /// Quality metrics, keyed by name.
    pub quality_metrics: BTreeMap<String, u64>,
    /// Number of distinct source snapshots represented by the handoff.
    pub source_snapshot_count: u64,
    /// Distinct source snapshot ids represented by the handoff.
    pub source_snapshot_ids: Vec<String>,
    /// Whether `source_snapshot_ids` was truncated by this builder.
    pub source_snapshot_truncated: bool,
}

/// Error returned while normalizing building-register floors into Silver rows.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum BuildingRegisterFloorSilverPlanError {
    /// Input data cannot be represented as a Silver building-register floor row.
    #[error("invalid building-register floor Silver input: {0}")]
    InvalidInput(String),
}

/// Normalizes building-register floor source rows into Silver rows.
///
/// # Errors
/// Returns `BuildingRegisterFloorSilverPlanError` when required lineage or source identity is
/// empty, or when row JSON serialization fails while computing checksums.
pub fn normalize_building_register_floor_silver_rows(
    input: &BuildingRegisterFloorSilverRowsInput<'_>,
) -> Result<Vec<BuildingRegisterFloorSilverRow>, BuildingRegisterFloorSilverPlanError> {
    normalize_building_register_floor_silver_rows_with_title_counts(input, &HashMap::new())
}

/// Normalizes building-register floor source rows into Silver rows, using
/// 표제부 (building-title) floor counts as the third witness for building-level
/// contradiction resolution.
///
/// `title_floor_counts` maps `mgm_bldrgst_pk` to the 지상층수 / 지하층수 counts.
/// Buildings absent from the map fall back to the two internal witnesses only
/// (identical to [`normalize_building_register_floor_silver_rows`]).
///
/// # Errors
/// Returns `BuildingRegisterFloorSilverPlanError` when required lineage or source identity is
/// empty, or when row JSON serialization fails while computing checksums.
pub fn normalize_building_register_floor_silver_rows_with_title_counts<
    S: std::hash::BuildHasher,
>(
    input: &BuildingRegisterFloorSilverRowsInput<'_>,
    title_floor_counts: &HashMap<String, BuildingFloorCounts, S>,
) -> Result<Vec<BuildingRegisterFloorSilverRow>, BuildingRegisterFloorSilverPlanError> {
    validate_lineage_part("source_snapshot_id", input.source_snapshot_id)
        .map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)?;
    validate_lineage_part("bronze_object_key", input.bronze_object_key)
        .map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)?;

    // Pass 1: per-row deterministic normalization plus the two witness numbers.
    let mut normalized: Vec<NormalizedBuildingRegisterFloor> =
        Vec::with_capacity(input.records.len());
    let mut evidence: Vec<FloorRowEvidence> = Vec::with_capacity(input.records.len());
    for record in input.records {
        validate_lineage_part("source_record_id", &record.source_record_id)
            .map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)?;
        validate_lineage_part("mgm_bldrgst_pk", &record.mgm_bldrgst_pk)
            .map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)?;
        let raw = raw_floor(record);
        let per_row = normalize_building_register_floor(raw);
        let (provider_number, label_number) = building_register_floor_evidence_numbers(raw);
        evidence.push(FloorRowEvidence {
            provider_number,
            label_number,
            attic_candidate: building_register_floor_label_is_attic(raw.floor_label),
            per_row: per_row.clone(),
        });
        normalized.push(per_row);
    }

    // Pass 2: building-level contradiction resolution, one building (동) in isolation
    // so a witness majority never leaks across buildings. Records may interleave
    // buildings, so group by management key rather than assuming contiguity.
    let mut group_indices: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, record) in input.records.iter().enumerate() {
        group_indices
            .entry(record.mgm_bldrgst_pk.as_str())
            .or_default()
            .push(index);
    }
    for (pk, indices) in &group_indices {
        let counts = title_floor_counts.get(*pk).copied().unwrap_or_default();
        let group: Vec<FloorRowEvidence> = indices.iter().map(|&i| evidence[i].clone()).collect();
        let resolved = resolve_building_floors(&group, counts);
        for (local, &global) in indices.iter().enumerate() {
            normalized[global] = resolved[local].clone();
        }
    }

    // Pass 3: build Silver rows from the (possibly resolved) results, each named by its natural
    // key. The batch must hold every row of a building, as the hub export's groups do.
    let occurrences = floor_key_occurrences(input.records)?;
    input
        .records
        .iter()
        .zip(normalized.iter())
        .zip(occurrences)
        .map(|((record, per_row), occurrence)| build_silver_row(record, per_row, occurrence, input))
        .collect()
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

fn floor_key_occurrences(
    records: &[BuildingRegisterFloorSourceRow],
) -> Result<Vec<u32>, BuildingRegisterFloorSilverPlanError> {
    let ranks = records
        .iter()
        .enumerate()
        .map(|(index, record)| {
            let index = u32::try_from(index).map_err(|_| {
                BuildingRegisterFloorSilverPlanError::InvalidInput(
                    "floor batch exceeds u32 rows".to_owned(),
                )
            })?;
            let facts = &record.facts;
            Ok(NaturalKeyRank::new(
                &floor_identity(record),
                &[
                    record.floor_type_name_raw.as_str(),
                    record.floor_label_raw.as_deref().unwrap_or(""),
                    facts.usage_code_raw.as_deref().unwrap_or(""),
                    facts.usage_detail_raw.as_deref().unwrap_or(""),
                    facts.area_m2_raw.as_deref().unwrap_or(""),
                ],
                index,
            ))
        })
        .collect::<Result<Vec<_>, BuildingRegisterFloorSilverPlanError>>()?;
    Ok(natural_key_occurrences(ranks))
}

fn raw_floor(record: &BuildingRegisterFloorSourceRow) -> RawBuildingRegisterFloor<'_> {
    RawBuildingRegisterFloor {
        floor_type_code: &record.floor_type_code_raw,
        floor_type_name: &record.floor_type_name_raw,
        floor_number: &record.floor_number_raw,
        floor_label: record.floor_label_raw.as_deref(),
    }
}

/// Builds a writer-neutral JSONL handoff from Silver building-register floor rows.
///
/// # Errors
/// Returns `BuildingRegisterFloorSilverPlanError` when a row has invalid required fields,
/// checksum shape, or JSON serialization fails.
pub fn build_building_register_floor_silver_handoff(
    rows: &[BuildingRegisterFloorSilverRow],
) -> Result<BuildingRegisterFloorSilverHandoff, BuildingRegisterFloorSilverPlanError> {
    let mut quality_metrics = required_quality_metrics(&SILVER_BUILDING_REGISTER_FLOORS);
    quality_metrics.insert("row_count".to_owned(), rows.len() as u64);
    quality_metrics.insert("proposal_required_count".to_owned(), 0);
    quality_metrics.insert("invalid_checksum_count".to_owned(), 0);

    let mut jsonl = String::new();
    let mut source_snapshot_ids = Vec::<String>::new();

    for row in rows {
        validate_handoff_row(row, &mut quality_metrics);
        if !source_snapshot_ids.contains(&row.source_snapshot_id) {
            source_snapshot_ids.push(row.source_snapshot_id.clone());
        }
        jsonl.push_str(
            &row_to_jsonl(row).map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)?,
        );
        jsonl.push('\n');
    }

    source_snapshot_ids.sort();
    Ok(BuildingRegisterFloorSilverHandoff {
        contract_table_name: SILVER_BUILDING_REGISTER_FLOORS.table_name.as_str(),
        table_columns: column_names(&SILVER_BUILDING_REGISTER_FLOORS),
        transport_columns: building_register_floor_transport_columns(),
        jsonl,
        quality_metrics,
        source_snapshot_count: source_snapshot_ids.len() as u64,
        source_snapshot_ids,
        source_snapshot_truncated: false,
    })
}

fn build_silver_row(
    record: &BuildingRegisterFloorSourceRow,
    normalized: &NormalizedBuildingRegisterFloor,
    occurrence: u32,
    input: &BuildingRegisterFloorSilverRowsInput<'_>,
) -> Result<BuildingRegisterFloorSilverRow, BuildingRegisterFloorSilverPlanError> {
    let mut row = BuildingRegisterFloorSilverRow {
        floor_row_id: natural_row_identity(
            "building-register-floor",
            &floor_identity(record),
            occurrence,
        ),
        mgm_bldrgst_pk: record.mgm_bldrgst_pk.clone(),
        floor_type_code_raw: record.floor_type_code_raw.clone(),
        floor_type_name_raw: record.floor_type_name_raw.clone(),
        floor_number_raw: record.floor_number_raw.clone(),
        floor_label_raw: record.floor_label_raw.clone(),
        area_m2: record.facts.area_m2_raw.as_deref().and_then(parse_area_m2),
        facts: record.facts.clone(),
        floor_kind: normalized.kind.wire_name().to_owned(),
        floor_number: normalized.floor_number,
        floor_index: normalized.floor_index,
        floor_display_ko: normalized.display_ko.clone(),
        normalization_status: normalized.status.wire_name().to_owned(),
        normalization_reason: normalized.reason.wire_name().to_owned(),
        source_record_id: record.source_record_id.clone(),
        source_snapshot_id: input.source_snapshot_id.to_owned(),
        bronze_object_key: input.bronze_object_key.to_owned(),
        source_line_number: record.source_line_number,
        valid_from_utc: input.valid_from_utc,
        valid_to_utc: None,
        ingested_at_utc: input.ingested_at_utc,
        row_checksum_sha256: String::new(),
    };
    row.row_checksum_sha256 =
        row_checksum(&row).map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)?;
    Ok(row)
}

/// Normalizes one data.go.kr building-register floor Bronze JSON payload into Silver rows.
///
/// This keeps the deterministic floor normalization SSOT in Rust while allowing multiple
/// storage writers, including JSONL diagnostics and Parquet lakehouse handoff, to share the same
/// row construction path.
///
/// # Errors
/// Returns `BuildingRegisterFloorSilverPlanError` when JSON parsing or source-row parsing fails.
pub fn normalize_building_register_floor_silver_rows_from_public_data_bronze_json(
    input: &PublicDataBuildingRegisterFloorBronzeJsonInput<'_>,
) -> Result<Vec<BuildingRegisterFloorSilverRow>, BuildingRegisterFloorSilverPlanError> {
    let payload = serde_json::from_slice::<JsonValue>(input.raw_payload).map_err(|error| {
        BuildingRegisterFloorSilverPlanError::InvalidInput(format!(
            "building-register floor Bronze JSON parse failed: {error}"
        ))
    })?;
    let records = parse_building_register_floor_source_rows_from_public_data_json(
        &payload,
        input.bronze_object_key,
    )?;
    normalize_building_register_floor_silver_rows(&BuildingRegisterFloorSilverRowsInput {
        records: &records,
        source_snapshot_id: input.source_snapshot_id,
        bronze_object_key: input.bronze_object_key,
        valid_from_utc: input.valid_from_utc,
        ingested_at_utc: input.ingested_at_utc,
    })
}

fn validate_handoff_row(
    row: &BuildingRegisterFloorSilverRow,
    quality_metrics: &mut BTreeMap<String, u64>,
) {
    record_required_string_quality("floor_row_id", &row.floor_row_id, quality_metrics);
    record_required_string_quality("mgm_bldrgst_pk", &row.mgm_bldrgst_pk, quality_metrics);
    record_required_string_quality("floor_kind", &row.floor_kind, quality_metrics);
    record_required_string_quality(
        "normalization_status",
        &row.normalization_status,
        quality_metrics,
    );
    record_required_string_quality(
        "normalization_reason",
        &row.normalization_reason,
        quality_metrics,
    );
    record_required_string_quality("source_record_id", &row.source_record_id, quality_metrics);
    record_required_string_quality(
        "source_snapshot_id",
        &row.source_snapshot_id,
        quality_metrics,
    );
    record_required_string_quality("bronze_object_key", &row.bronze_object_key, quality_metrics);
    record_required_string_quality(
        "row_checksum_sha256",
        &row.row_checksum_sha256,
        quality_metrics,
    );

    if row.normalization_status == "proposal_required" {
        increment_metric(quality_metrics, "proposal_required_count");
    }
    if Sha256Hex::parse(&row.row_checksum_sha256).is_err() {
        increment_metric(quality_metrics, "invalid_checksum_count");
    }
}
