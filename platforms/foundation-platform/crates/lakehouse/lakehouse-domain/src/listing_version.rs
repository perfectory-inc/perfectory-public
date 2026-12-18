//! A listing's history: every version the listing store appended, one row each (root ADR-0658 §1).
//!
//! The store (`listing.listing_version` in the foundation database) is the write record; each version
//! goes out with its outbox event `listing.version.appended.v1`, which carries the whole version. The
//! lane `listing_version_silver_load` appends the events this table does not hold, once each, so the
//! table is the lakehouse's history of the store and the read copies (lists, counts, search) are
//! built from it. A version is never rewritten: the store refuses it, and so does the lane.
use crate::lakehouse::{
    LakehouseColumn, LakehouseLayer, LakehouseLoadUnit, LakehousePhysicalFormat,
    LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract, LakehouseWriteDistribution,
};

const fn column(name: &'static str, logical_type: &'static str, required: bool) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required,
    }
}

const LISTING_VERSION_COLUMNS: &[LakehouseColumn] = &[
    column("listing_id", "string", true),
    column("version", "long", true),
    column("status", "string", true),
    column("published_at", "timestamp", false),
    column("updated_at", "timestamp", true),
    column("primary_pnu", "string", false),
    column("place_id", "string", false),
    column("contract", "string", true),
    column("recorded_at", "timestamp", true),
    column("listing_json", "string", true),
    column("event_id", "string", true),
    column("export_batch_id", "string", true),
    column("ingested_at_utc", "timestamp", true),
];

/// Every version of every listing, as the store appended it (root ADR-0658 §1).
///
/// `listing_json` is the version's whole document in the shape of the contract `contract` names
/// (`config/listing.contract.json`); the columns before it are the store's fixed columns, which no
/// field redesign moves.
pub const SILVER_LISTING_VERSION: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("silver.listing_version"),
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Events {
        canonical_reader: None,
    },
    columns: LISTING_VERSION_COLUMNS,
    partition_spec: &[],
    sort_order: &["listing_id", "version"],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[
        "(listing_id, version, export_batch_id) unique; a reader takes each version's newest load",
        "listing_json is the version's whole document under its contract",
        "append_only",
    ],
    // One run appends the store's versions the table does not hold, as one batch.
    load: LakehouseLoadUnit::Run {
        column: "export_batch_id",
    },
};
