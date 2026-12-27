//! What the check of a sale's papers said of each file: a screen is given the address of the file it says is shown for it.

use crate::lakehouse::{
    LakehouseColumn, LakehouseCurrentRowLatest, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract,
    LakehouseWriteDistribution,
};

const fn column(name: &'static str, logical_type: &'static str) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required: true,
    }
}

const fn optional(name: &'static str, logical_type: &'static str) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required: false,
    }
}

const KEY: &[&str] = &["sha256"];

/// One row per file and check of it, whichever source named the file; the newest check stands.
///
/// A file with no row has not been checked, and is not shown.
pub const SILVER_MEDIA_PAPER_CHECK: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.media_paper_check"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: KEY,
        newest_first: &["checked_at_utc", "run_id"],
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: &[
        column("sha256", "string"),
        column("media_format", "string"),
        // "shown", "withheld", or "unread": a page could not be read, so it is not shown either.
        column("outcome", "string"),
        column("page_count", "int"),
        // The pages that are pictures, read by Tesseract.
        column("scan_count", "int"),
        column("checker_version", "string"),
        column("checked_at_utc", "timestamp"),
        column("run_id", "string"),
        // The file a screen opens for it: the paper itself, or of an appraisal the pages that may be shown as a file of
        // their own. None of a paper that is not shown.
        optional("shown_sha256", "string"),
        optional("shown_size_bytes", "long"),
    ],
    partition_spec: &[],
    sort_order: KEY,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &["append_only", "(sha256, run_id) unique"],
    load: LakehouseLoadUnit::Run { column: "run_id" },
};
