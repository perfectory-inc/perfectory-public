use std::{path::PathBuf, sync::Arc};

use anyhow::{Context, Result};
use arrow_array::{
    builder::{Int32Builder, Int64Builder, StringBuilder, TimestampMillisecondBuilder},
    ArrayRef, RecordBatch,
};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use lakehouse_application::BuildingRegisterUnitSilverRow;

use foundation_publisher_silver::bounded_parquet_writer::BoundedParquetWriter;

use super::{create_file_writer, prepare_clean_output_dir};

pub(crate) struct ParquetUnitRowWriter {
    inner: BoundedParquetWriter<BuildingRegisterUnitSilverRow>,
}

impl ParquetUnitRowWriter {
    pub(crate) fn new(path: PathBuf, chunk_rows: Option<usize>) -> Result<Self> {
        Ok(Self {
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

    pub(crate) fn write_rows(&mut self, rows: &[BuildingRegisterUnitSilverRow]) -> Result<()> {
        self.inner.write_rows(rows)
    }

    pub(crate) fn flush(&mut self) -> Result<()> {
        self.inner.flush()
    }
}

fn build_schema() -> Schema {
    Schema::new(vec![
        Field::new("unit_row_id", DataType::Utf8, false),
        Field::new("mgm_bldrgst_pk", DataType::Utf8, false),
        Field::new("pnu", DataType::Utf8, true),
        Field::new("register_parcel_key", DataType::Utf8, false),
        Field::new("dong_join_name", DataType::Utf8, true),
        Field::new("dong_name_raw", DataType::Utf8, true),
        Field::new("unit_name_raw", DataType::Utf8, true),
        Field::new("unit_number", DataType::Int32, true),
        Field::new("unit_label_ko", DataType::Utf8, true),
        Field::new("unit_designation", DataType::Utf8, true),
        Field::new("unit_designation_normalized", DataType::Utf8, true),
        Field::new("floor_kind", DataType::Utf8, false),
        Field::new("floor_index", DataType::Int32, true),
        Field::new("floor_number", DataType::Int32, true),
        Field::new("building_mgm_bldrgst_pk", DataType::Utf8, true),
        Field::new("building_link_method", DataType::Utf8, false),
        Field::new("building_link_source_record_id", DataType::Utf8, true),
        Field::new("building_link_input_sha256", DataType::Utf8, true),
        Field::new("building_link_reason", DataType::Utf8, true),
        Field::new("building_main_or_annex", DataType::Utf8, true),
        Field::new("building_title_unit_count", DataType::Int32, true),
        Field::new("normalization_status", DataType::Utf8, false),
        Field::new("normalization_reason", DataType::Utf8, false),
        Field::new("normalization_application_id", DataType::Utf8, true),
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
    ])
}

fn rows_to_batch(
    rows: &[BuildingRegisterUnitSilverRow],
    schema: Arc<Schema>,
) -> Result<RecordBatch> {
    let mut unit_row_id = StringBuilder::new();
    let mut mgm_bldrgst_pk = StringBuilder::new();
    let mut pnu = StringBuilder::new();
    let mut register_parcel_key = StringBuilder::new();
    let mut dong_join_name = StringBuilder::new();
    let mut dong_name_raw = StringBuilder::new();
    let mut unit_name_raw = StringBuilder::new();
    let mut unit_number = Int32Builder::new();
    let mut unit_label_ko = StringBuilder::new();
    let mut unit_designation = StringBuilder::new();
    let mut unit_designation_normalized = StringBuilder::new();
    let mut floor_kind = StringBuilder::new();
    let mut floor_index = Int32Builder::new();
    let mut floor_number = Int32Builder::new();
    let mut building_mgm_bldrgst_pk = StringBuilder::new();
    let mut building_link_method = StringBuilder::new();
    let mut building_link_source_record_id = StringBuilder::new();
    let mut building_link_input_sha256 = StringBuilder::new();
    let mut building_link_reason = StringBuilder::new();
    let mut building_main_or_annex = StringBuilder::new();
    let mut building_title_unit_count = Int32Builder::new();
    let mut normalization_status = StringBuilder::new();
    let mut normalization_reason = StringBuilder::new();
    let mut normalization_application_id = StringBuilder::new();
    let mut source_record_id = StringBuilder::new();
    let mut source_snapshot_id = StringBuilder::new();
    let mut bronze_object_key = StringBuilder::new();
    let mut source_line_number = Int64Builder::new();
    let mut valid_from_utc = TimestampMillisecondBuilder::new();
    let mut ingested_at_utc = TimestampMillisecondBuilder::new();
    let mut row_checksum_sha256 = StringBuilder::new();

    for row in rows {
        unit_row_id.append_value(&row.unit_row_id);
        mgm_bldrgst_pk.append_value(&row.mgm_bldrgst_pk);
        append_optional_string(&mut pnu, row.pnu.as_deref());
        register_parcel_key.append_value(&row.register_parcel_key);
        append_optional_string(&mut dong_join_name, row.dong_join_name.as_deref());
        dong_name_raw.append_value(&row.dong_name_raw);
        unit_name_raw.append_value(&row.unit_name_raw);
        append_optional_i32(
            &mut unit_number,
            row.unit_number.and_then(|value| i32::try_from(value).ok()),
        );
        append_optional_string(&mut unit_label_ko, row.unit_label_ko.as_deref());
        append_optional_string(&mut unit_designation, row.unit_designation.as_deref());
        append_optional_string(
            &mut unit_designation_normalized,
            row.unit_designation_normalized.as_deref(),
        );
        floor_kind.append_value(&row.floor_kind);
        append_optional_i32(&mut floor_index, row.floor_index.map(i32::from));
        append_optional_i32(&mut floor_number, row.floor_number.map(i32::from));
        append_optional_string(
            &mut building_mgm_bldrgst_pk,
            row.building_mgm_bldrgst_pk.as_deref(),
        );
        building_link_method.append_value(&row.building_link_method);
        append_optional_string(
            &mut building_link_source_record_id,
            row.building_link_source_record_id.as_deref(),
        );
        append_optional_string(
            &mut building_link_input_sha256,
            row.building_link_input_sha256.as_deref(),
        );
        append_optional_string(
            &mut building_link_reason,
            row.building_link_reason.as_deref(),
        );
        append_optional_string(
            &mut building_main_or_annex,
            row.building_main_or_annex.as_deref(),
        );
        append_optional_i32(
            &mut building_title_unit_count,
            row.building_title_unit_count
                .and_then(|value| i32::try_from(value).ok()),
        );
        normalization_status.append_value(&row.normalization_status);
        normalization_reason.append_value(&row.normalization_reason);
        append_optional_string(
            &mut normalization_application_id,
            row.normalization_application_id.as_deref(),
        );
        source_record_id.append_value(&row.source_record_id);
        source_snapshot_id.append_value(&row.source_snapshot_id);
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
            Arc::new(unit_row_id.finish()) as ArrayRef,
            Arc::new(mgm_bldrgst_pk.finish()),
            Arc::new(pnu.finish()),
            Arc::new(register_parcel_key.finish()),
            Arc::new(dong_join_name.finish()),
            Arc::new(dong_name_raw.finish()),
            Arc::new(unit_name_raw.finish()),
            Arc::new(unit_number.finish()),
            Arc::new(unit_label_ko.finish()),
            Arc::new(unit_designation.finish()),
            Arc::new(unit_designation_normalized.finish()),
            Arc::new(floor_kind.finish()),
            Arc::new(floor_index.finish()),
            Arc::new(floor_number.finish()),
            Arc::new(building_mgm_bldrgst_pk.finish()),
            Arc::new(building_link_method.finish()),
            Arc::new(building_link_source_record_id.finish()),
            Arc::new(building_link_input_sha256.finish()),
            Arc::new(building_link_reason.finish()),
            Arc::new(building_main_or_annex.finish()),
            Arc::new(building_title_unit_count.finish()),
            Arc::new(normalization_status.finish()),
            Arc::new(normalization_reason.finish()),
            Arc::new(normalization_application_id.finish()),
            Arc::new(source_record_id.finish()),
            Arc::new(source_snapshot_id.finish()),
            Arc::new(bronze_object_key.finish()),
            Arc::new(source_line_number.finish()),
            Arc::new(valid_from_utc.finish()),
            Arc::new(ingested_at_utc.finish()),
            Arc::new(row_checksum_sha256.finish()),
        ],
    )
    .context("failed to build building-register unit Parquet batch")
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
