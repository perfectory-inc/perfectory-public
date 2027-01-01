//! 한국산업단지공단 전국등록공장현황, one row per factory of each edition, keyed to a PNU found from
//! its address.
//!
//! The provider gives no PNU and no stable factory key (순번 is a per-file surrogate), so an edition is
//! appended whole and a reader takes the rows of the newest `source_snapshot_id` (the file's 기준일).
//! Each row says which step found its PNU, or why none did.

use crate::lakehouse::{
    LakehouseColumn, LakehouseEditionRead, LakehouseLayer, LakehouseLoadUnit,
    LakehousePhysicalFormat, LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract,
    LakehouseWriteDistribution,
};

pub const fn column(
    name: &'static str,
    logical_type: &'static str,
    required: bool,
) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required,
    }
}

const SILVER_REGISTERED_FACTORY_COLUMNS: &[LakehouseColumn] = &[
    column("serial_no", "long", false),
    column("company_name", "string", false),
    column("complex_name", "string", false),
    column("products", "string", false),
    column("factory_address_raw", "string", false),
    column("pnu", "string", false),
    // The step that found the PNU: `jibun_address`, `road_address` (the building register),
    // `road_address_official` (the official road address base, where the register has none) or
    // `road_address_representative` (the register has several lots; this is the official one of them).
    column("pnu_basis", "string", false),
    column("pnu_unresolved_reason", "string", false),
    // The lot the building register gives a `road_address_official` row, when the parcel edition no longer
    // holds it; null on every other row.
    column("register_pnu", "string", false),
    // How many PNUs the address matched; 1 when resolved, more when ambiguous.
    column("pnu_candidate_count", "int", false),
    column("legal_dong_code", "string", false),
    column("source_record_id", "string", true),
    column("source_line_number", "int", true),
    column("source_snapshot_id", "string", true),
    column("ingested_at_utc", "timestamp", true),
];

/// A table of a provider file's whole editions whose rows are placed by their address: every row of every edition,
/// with the PNU its address resolved to.
pub const fn placed_editions(
    table_name: &'static str,
    columns: &'static [LakehouseColumn],
) -> LakehouseTableContract {
    LakehouseTableContract {
        table_name: crate::TableName::new(table_name),
        layer: LakehouseLayer::Silver,
        physical_format: LakehousePhysicalFormat::Parquet,
        serving_role: LakehouseServingRole::Canonical,
        current_row_predicate: None,
        row_versions: LakehouseRowVersions::Editions {
            edition_column: "source_snapshot_id",
            // The edition id is the provider's 기준일 (`YYYYMMDD`); a reload of one 기준일 outranks its
            // earlier load, and an older 기준일 loaded later never does.
            newest_first: &["source_snapshot_id", "ingested_at_utc"],
            per: &[],
            read: LakehouseEditionRead::Newest,
        },
        columns,
        partition_spec: &[],
        sort_order: &["pnu", "source_line_number"],
        write_distribution: LakehouseWriteDistribution::Hash,
        quality_gates: &[
            "append_only",
            "a reader takes the rows of the newest source_snapshot_id",
            "pnu is set exactly when pnu_basis is set and pnu_unresolved_reason is not",
            "(source_record_id, source_line_number) unique",
        ],
        // One provider file (one Bronze zip) is one load.
        load: LakehouseLoadUnit::Object {
            column: "source_record_id",
            object_prefix: None,
            object_suffix_separator: None,
        },
    }
}

/// Every row of every edition of the registered-factory file, with the PNU its address resolved to.
pub const SILVER_REGISTERED_FACTORY: LakehouseTableContract = placed_editions(
    "silver.registered_factory",
    SILVER_REGISTERED_FACTORY_COLUMNS,
);
