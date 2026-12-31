//! What the documents of an industrial complex's notices say of it, read by the intelligence
//! platform's image and written by the publisher.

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

const COMPLEX_KEY: &[&str] = &["official_complex_code"];

/// Foundation's own read of the facts for each industrial complex's panel.
///
/// Only the kinds the hand-checked gate admits (§5), each from the newest notice that states it
/// with the page it was read on. Written only by the lane `complex_document_facts`, which appends a
/// row for each complex it read in the run; the newest row per complex is served.
pub const GOLD_COMPLEX_DOCUMENT_FACTS: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.industrial_complex_document_fact"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    // A run's id is its UTC start (`YYYYMMDDTHHMMSSZ`): the newest run's row is the one read.
    row_versions: LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {
        key: COMPLEX_KEY,
        newest_first: &["run_id"],
        removal_column: None,
        not_content: &[],
        keep_ties: false,
    }),
    columns: &[
        column("official_complex_code", "string", true),
        column("document_facts_json", "string", true),
        column("fact_count", "long", true),
        column("fact_extractor_version", "string", true),
        column("accuracy_gate_json", "string", true),
        column("folded_at_utc", "timestamp", true),
        column("run_id", "string", true),
    ],
    partition_spec: &[],
    sort_order: COMPLEX_KEY,
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "append_only",
        "(official_complex_code, run_id) unique",
        "every fact's (fact_kind, method, page_method) is in the row's accuracy_gate_json",
        "fact_count is the number of facts in document_facts_json",
    ],
    load: LakehouseLoadUnit::Run { column: "run_id" },
};
