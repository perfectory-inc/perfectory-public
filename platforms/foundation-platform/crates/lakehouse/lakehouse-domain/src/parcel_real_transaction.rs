//! The deals of each place, one row a place: what a document's deals and the filters over them are read from.

use crate::lakehouse::{
    LakehouseColumn, LakehouseLayer, LakehouseLoadUnit, LakehousePhysicalFormat, LakehouseRowKey,
    LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract, LakehouseWriteDistribution,
};

const fn column(name: &'static str, logical_type: &'static str, required: bool) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required,
    }
}

/// The shape of `gold.parcel_real_transaction`: a row exists only for a place that has a deal.
pub const GOLD_PARCEL_REAL_TRANSACTION: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.parcel_real_transaction"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["pnu"]),
    },
    columns: &[
        column("pnu", "string", true),
        column("real_transaction_json", "string", true),
        column("transaction_total", "long", false),
        column("place_id", "string", false),
        column("place_unit", "string", false),
        column("row_digest", "string", true),
        column("source_snapshot_id", "string", true),
        column("published_at_utc", "string", true),
    ],
    partition_spec: &["source_snapshot_id"],
    sort_order: &["pnu"],
    write_distribution: LakehouseWriteDistribution::Range,
    quality_gates: &[
        "one row per pnu",
        "pnu matches the cadastral grammar",
        "every row has its section",
        "row_digest contains content only",
        "published_at_utc is present",
    ],
    load: LakehouseLoadUnit::Derived,
};
