//! JSONL transport contract for the industrial-complex Silver load.
//!
//! `LakehousePhysicalFormat` deliberately has no JSONL member: a JSONL handoff is writer input,
//! not lakehouse table storage. The Spark job still needs a fixed column set and fixed value
//! domains for its input, and both a Rust producer and the Python job must agree on them. This
//! module is that single definition; the Spark-facing artifact exports it and
//! `tests/lakehouse_contract_artifact.rs` fails when the export drifts.

use crate::lakehouse::SILVER_INDUSTRIAL_COMPLEXES;

/// Dataset name of the JSONL input the Silver load reads (`run-industrial-complex-silver`).
pub const BRONZE_INDUSTRIAL_COMPLEXES_RAW_JSONL: &str = "bronze.industrial_complexes_raw_jsonl";

/// `silver.industrial_complex` columns the Bronze-to-Silver job computes for itself.
///
/// A JSONL producer must not supply these: `complex_id` and `complex_name_normalized` are
/// derived, and `valid_to_utc` is a literal null in the job.
pub const INDUSTRIAL_COMPLEX_SILVER_JOB_DERIVED_COLUMNS: &[&str] =
    &["complex_id", "complex_name_normalized", "valid_to_utc"];

/// How `silver.industrial_complex` knows a complex's `parent_official_complex_code`.
///
/// The one list of the methods (owner 2026-12-09 "official first, a marked inference, replaced
/// automatically"; coordinator 2026-12-18):
///
/// - `official`: ILIS names the parent itself (`danji_up_cd`). It always wins over an inference.
/// - `inferred_code_scheme`: ILIS leaves `danji_up_cd` empty (every row of the 2026-12-18 list) and
///   states only the level (`sub_dan`). A level-1 complex whose code is a level-0 code's five
///   leading characters and a digit 1-9 (`126011` under `126010`) is read as that complex's part:
///   in all 38 such families measured 2026-12-18 the level-0 area is the sum of its level-1 areas.
///   A level-2 complex (`12601A`) shares those five characters with every level-1 sibling, so no
///   code names its parent and it is left without one.
pub const INDUSTRIAL_COMPLEX_PARENT_METHOD_WIRE_VALUES: &[&str] =
    &["official", "inferred_code_scheme"];

/// Columns a `bronze.industrial_complexes_raw_jsonl` record must carry, in Silver contract order.
#[must_use]
pub fn bronze_industrial_complexes_raw_jsonl_columns() -> Vec<&'static str> {
    SILVER_INDUSTRIAL_COMPLEXES
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| !INDUSTRIAL_COMPLEX_SILVER_JOB_DERIVED_COLUMNS.contains(name))
        .collect()
}
