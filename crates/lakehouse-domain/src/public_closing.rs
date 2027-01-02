//! What is not shown now: a sale, a file, a parcel's document or a whole lane that was closed and not opened again.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract,
    LakehouseWriteDistribution,
};

const fn column(name: &'static str, logical_type: &'static str, required: bool) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required,
    }
}

/// One row per thing a closing closes or opens again; the newest revision of a thing stands, so the current rows are what
/// is closed now.
///
/// A closed sale is a row of itself (`case`), of each place its documents are under (`document`) and of each file it names
/// (`file`), all of one revision and all with its case columns. A document, a file or a lane closed by its own name has
/// none: opening a sale opens no such row.
pub const SILVER_PUBLIC_CLOSING: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.public_closing"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: &["subject"],
        newest_first: &["revision"],
        removal_column: Some("row_state"),
        not_content: &[],
        keep_ties: false,
    }),
    columns: &[
        // One per closing or opening: its time in milliseconds, so that none is used again though the table were lost.
        column("revision", "long", true),
        // "closed", or "removed" once it was opened again.
        column("row_state", "string", true),
        // What the row closes, as one value that is never empty: its kind and every column below it uses, joined by "/".
        column("subject", "string", true),
        // "case", "document", "file" or "lane".
        column("kind", "string", true),
        // A court sale's case.
        column("court_office_code", "string", false),
        column("case_no", "string", false),
        // An Onbid sale's 물건관리번호.
        column("cltr_mng_no", "string", false),
        // The by-PNU lane a document or a lane row is of.
        column("lane", "string", false),
        column("place_id", "string", false),
        // The SHA-256 a public file's address names, its 64 characters.
        column("file_hash", "string", false),
        column("recorded_at_utc", "timestamp", true),
        column("run_id", "string", true),
    ],
    partition_spec: &[],
    sort_order: &["subject"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &["append_only", "one revision per run_id"],
    load: LakehouseLoadUnit::Run { column: "run_id" },
};
