use std::{path::PathBuf, sync::Arc};

use anyhow::{Context, Result};
use arrow_array::{
    builder::{
        Float64Builder, Int32Builder, Int64Builder, StringBuilder, TimestampMillisecondBuilder,
    },
    ArrayRef, RecordBatch,
};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use lakehouse_application::BuildingRegisterUnitAreaSilverRow;

use foundation_publisher_silver::bounded_parquet_writer::BoundedParquetWriter;

use super::{create_file_writer, prepare_clean_output_dir};

/// A row and the part it is written to: the table's load identity (`source_part_id`, root
/// ADR-0391 addendum), which the row itself does not hold.
#[derive(Clone, serde::Serialize)]
pub(crate) struct PartRow {
    row: BuildingRegisterUnitAreaSilverRow,
    /// The part's object key; a release written whole is one part, named by its snapshot id.
    #[serde(skip)]
    part: Option<Arc<str>>,
}

pub(crate) struct ParquetUnitAreaRowWriter {
    inner: BoundedParquetWriter<PartRow>,
    part: Option<Arc<str>>,
}

impl ParquetUnitAreaRowWriter {
    /// `part` names the handoff part every row is written to; `None` for a release written whole.
    pub(crate) fn new(
        path: PathBuf,
        chunk_rows: Option<usize>,
        part: Option<&str>,
    ) -> Result<Self> {
        Ok(Self {
            part: part.map(Arc::from),
            inner: BoundedParquetWriter::new(
                path,
                chunk_rows,
                Arc::new(build_schema()),
                rows_to_batch,
                create_file_writer,
                prepare_clean_output_dir,
            )?,
        })
    }

    pub(crate) fn write_rows(&mut self, rows: &[BuildingRegisterUnitAreaSilverRow]) -> Result<()> {
        let rows: Vec<PartRow> = rows
            .iter()
            .map(|row| PartRow {
                row: row.clone(),
                part: self.part.clone(),
            })
            .collect();
        self.inner.write_rows(&rows)
    }

    pub(crate) fn flush(&mut self) -> Result<()> {
        self.inner.flush()
    }
}

fn build_schema() -> Schema {
    Schema::new(vec![
        Field::new("area_row_id", DataType::Utf8, false),
        Field::new("mgm_bldrgst_pk", DataType::Utf8, false),
        Field::new("register_kind_name_raw", DataType::Utf8, true),
        Field::new("register_type_name_raw", DataType::Utf8, true),
        Field::new("pnu", DataType::Utf8, true),
        Field::new("register_parcel_key", DataType::Utf8, false),
        Field::new("dong_name_raw", DataType::Utf8, true),
        Field::new("unit_name_raw", DataType::Utf8, true),
        Field::new("unit_designation", DataType::Utf8, true),
        Field::new("floor_kind", DataType::Utf8, false),
        Field::new("floor_index", DataType::Int32, true),
        Field::new("floor_number", DataType::Int32, true),
        Field::new("floor_label_raw", DataType::Utf8, true),
        Field::new("area_kind", DataType::Utf8, false),
        Field::new("area_kind_name_raw", DataType::Utf8, true),
        Field::new("main_or_annex_name_raw", DataType::Utf8, true),
        Field::new("structure_name_raw", DataType::Utf8, true),
        Field::new("usage_code_raw", DataType::Utf8, true),
        Field::new("usage_name_raw", DataType::Utf8, true),
        Field::new("usage_detail_raw", DataType::Utf8, true),
        Field::new("area_m2", DataType::Float64, true),
        Field::new("area_m2_raw", DataType::Utf8, true),
        Field::new("created_date_raw", DataType::Utf8, true),
        Field::new("normalization_status", DataType::Utf8, false),
        Field::new("normalization_reason", DataType::Utf8, false),
        Field::new("source_record_id", DataType::Utf8, false),
        Field::new("source_snapshot_id", DataType::Utf8, false),
        Field::new("bronze_object_key", DataType::Utf8, false),
        Field::new("source_line_number", DataType::Int64, true),
        Field::new(
            "valid_from_utc",
            DataType::Timestamp(TimeUnit::Millisecond, None),
            false,
        ),
        Field::new(
            "ingested_at_utc",
            DataType::Timestamp(TimeUnit::Millisecond, None),
            false,
        ),
        Field::new("row_checksum_sha256", DataType::Utf8, false),
        // A release written whole is one part, named by its run (root ADR-0391 addendum).
        Field::new("source_part_id", DataType::Utf8, false),
    ])
}

fn rows_to_batch(rows: &[PartRow], schema: Arc<Schema>) -> Result<RecordBatch> {
    let mut area_row_id = StringBuilder::new();
    let mut mgm_bldrgst_pk = StringBuilder::new();
    let mut register_kind_name_raw = StringBuilder::new();
    let mut register_type_name_raw = StringBuilder::new();
    let mut pnu = StringBuilder::new();
    let mut register_parcel_key = StringBuilder::new();
    let mut dong_name_raw = StringBuilder::new();
    let mut unit_name_raw = StringBuilder::new();
    let mut unit_designation = StringBuilder::new();
    let mut floor_kind = StringBuilder::new();
    let mut floor_index = Int32Builder::new();
    let mut floor_number = Int32Builder::new();
    let mut floor_label_raw = StringBuilder::new();
    let mut area_kind = StringBuilder::new();
    let mut area_kind_name_raw = StringBuilder::new();
    let mut main_or_annex_name_raw = StringBuilder::new();
    let mut structure_name_raw = StringBuilder::new();
    let mut usage_code_raw = StringBuilder::new();
    let mut usage_name_raw = StringBuilder::new();
    let mut usage_detail_raw = StringBuilder::new();
    let mut area_m2 = Float64Builder::new();
    let mut area_m2_raw = StringBuilder::new();
    let mut created_date_raw = StringBuilder::new();
    let mut normalization_status = StringBuilder::new();
    let mut normalization_reason = StringBuilder::new();
    let mut source_record_id = StringBuilder::new();
    let mut source_snapshot_id = StringBuilder::new();
    let mut source_part_id = StringBuilder::new();
    let mut bronze_object_key = StringBuilder::new();
    let mut source_line_number = Int64Builder::new();
    let mut valid_from_utc = TimestampMillisecondBuilder::new();
    let mut ingested_at_utc = TimestampMillisecondBuilder::new();
    let mut row_checksum_sha256 = StringBuilder::new();

    for PartRow { row, part } in rows {
        area_row_id.append_value(&row.area_row_id);
        mgm_bldrgst_pk.append_value(&row.mgm_bldrgst_pk);
        register_kind_name_raw.append_value(&row.register_kind_name_raw);
        register_type_name_raw.append_value(&row.register_type_name_raw);
        append_optional_string(&mut pnu, row.pnu.as_deref());
        register_parcel_key.append_value(&row.register_parcel_key);
        dong_name_raw.append_value(&row.dong_name_raw);
        unit_name_raw.append_value(&row.unit_name_raw);
        append_optional_string(&mut unit_designation, row.unit_designation.as_deref());
        floor_kind.append_value(&row.floor_kind);
        append_optional_i32(&mut floor_index, row.floor_index.map(i32::from));
        append_optional_i32(&mut floor_number, row.floor_number.map(i32::from));
        floor_label_raw.append_value(&row.floor_label_raw);
        area_kind.append_value(&row.area_kind);
        area_kind_name_raw.append_value(&row.area_kind_name_raw);
        main_or_annex_name_raw.append_value(&row.main_or_annex_name_raw);
        structure_name_raw.append_value(&row.structure_name_raw);
        usage_code_raw.append_value(&row.usage_code_raw);
        usage_name_raw.append_value(&row.usage_name_raw);
        usage_detail_raw.append_value(&row.usage_detail_raw);
        append_optional_f64(&mut area_m2, row.area_m2);
        area_m2_raw.append_value(&row.area_m2_raw);
        created_date_raw.append_value(&row.created_date_raw);
        normalization_status.append_value(&row.normalization_status);
        normalization_reason.append_value(&row.normalization_reason);
        source_record_id.append_value(&row.source_record_id);
        source_snapshot_id.append_value(&row.source_snapshot_id);
        source_part_id.append_value(part.as_deref().unwrap_or(&row.source_snapshot_id));
        bronze_object_key.append_value(&row.bronze_object_key);
        append_optional_i64(
            &mut source_line_number,
            row.source_line_number
                .and_then(|value| i64::try_from(value).ok()),
        );
        valid_from_utc.append_value(row.valid_from_utc.timestamp_millis());
        ingested_at_utc.append_value(row.ingested_at_utc.timestamp_millis());
        row_checksum_sha256.append_value(&row.row_checksum_sha256);
    }

    RecordBatch::try_new(
        schema,
        vec![
            Arc::new(area_row_id.finish()) as ArrayRef,
            Arc::new(mgm_bldrgst_pk.finish()),
            Arc::new(register_kind_name_raw.finish()),
            Arc::new(register_type_name_raw.finish()),
            Arc::new(pnu.finish()),
            Arc::new(register_parcel_key.finish()),
            Arc::new(dong_name_raw.finish()),
            Arc::new(unit_name_raw.finish()),
            Arc::new(unit_designation.finish()),
            Arc::new(floor_kind.finish()),
            Arc::new(floor_index.finish()),
            Arc::new(floor_number.finish()),
            Arc::new(floor_label_raw.finish()),
            Arc::new(area_kind.finish()),
            Arc::new(area_kind_name_raw.finish()),
            Arc::new(main_or_annex_name_raw.finish()),
            Arc::new(structure_name_raw.finish()),
            Arc::new(usage_code_raw.finish()),
            Arc::new(usage_name_raw.finish()),
            Arc::new(usage_detail_raw.finish()),
            Arc::new(area_m2.finish()),
            Arc::new(area_m2_raw.finish()),
            Arc::new(created_date_raw.finish()),
            Arc::new(normalization_status.finish()),
            Arc::new(normalization_reason.finish()),
            Arc::new(source_record_id.finish()),
            Arc::new(source_snapshot_id.finish()),
            Arc::new(bronze_object_key.finish()),
            Arc::new(source_line_number.finish()),
            Arc::new(valid_from_utc.finish()),
            Arc::new(ingested_at_utc.finish()),
            Arc::new(row_checksum_sha256.finish()),
            Arc::new(source_part_id.finish()),
        ],
    )
    .context("failed to build building-register unit-area Parquet batch")
}

fn append_optional_string(builder: &mut StringBuilder, value: Option<&str>) {
    match value {
        Some(value) => builder.append_value(value),
        None => builder.append_null(),
    }
}

fn append_optional_i32(builder: &mut Int32Builder, value: Option<i32>) {
    match value {
        Some(value) => builder.append_value(value),
        None => builder.append_null(),
    }
}

fn append_optional_i64(builder: &mut Int64Builder, value: Option<i64>) {
    match value {
        Some(value) => builder.append_value(value),
        None => builder.append_null(),
    }
}

fn append_optional_f64(builder: &mut Float64Builder, value: Option<f64>) {
    match value {
        Some(value) => builder.append_value(value),
        None => builder.append_null(),
    }
}
