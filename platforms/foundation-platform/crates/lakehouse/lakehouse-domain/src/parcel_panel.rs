//! Gold projection carrying one parcel's complete public panel payload.
//!
//! One row per PNU, with each panel section pre-aggregated into a JSON string column shaped
//! exactly like the `foundation-contracts` response DTO the Catalog API serves from Postgres.
//! The by-PNU serving export re-parses those columns through the same DTOs before writing the
//! baked object, so a section the API could not serve cannot be baked either.

use crate::lakehouse::{
    LakehouseColumn, LakehouseLayer, LakehouseLoadUnit, LakehousePhysicalFormat, LakehouseRowKey,
    LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract, LakehouseWriteDistribution,
};

const GOLD_PARCEL_PANEL_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "pnu",
        logical_type: "string",
        required: true,
    },
    // Postgres-curated parcel kind. The lakehouse has no producer for it, so
    // the projection carries null until a merge path is decided; the column stays so that
    // decision changes data, not schema.
    LakehouseColumn {
        name: "kind",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "area_m2",
        logical_type: "long",
        required: false,
    },
    LakehouseColumn {
        name: "zonings_json",
        logical_type: "string",
        required: true,
    },
    // Every other line the 토지이용계획 holds of the parcel, 접함 included. Null when it holds none
    // of the parcel at all, which is not the same as an empty list.
    LakehouseColumn {
        name: "regulations_json",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "price_json",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "characteristics_json",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "forest_ledger_json",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "transfer_history_json",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "land_rights_json",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "land_right_total",
        logical_type: "long",
        required: true,
    },
    // The parcel's lineage edges, both directions, as a sorted JSON array of
    // {predecessor_pnu, successor_pnu, relation, cardinality, effective_date, grade}; null when the
    // parcel has none or the run does not carry the lineage.
    LakehouseColumn {
        name: "lineage_json",
        logical_type: "string",
        required: false,
    },
    // Sections that came from an older PNU through the parcel lineage, as a JSON object
    // {section: "lineage:<grade>"} (official 1:1 links only); null when every
    // section is the map PNU's own.
    LakehouseColumn {
        name: "attached_via_json",
        logical_type: "string",
        required: false,
    },
    // The 법정동 the PNU's first ten digits are, as the newest snapshot of
    // `silver.legal_dong_code` names it: {name, lowest_name}; null when that snapshot
    // does not hold the code as existing. Nullable so the column reaches the production table
    // without a backfill; the digest skips it while null.
    LakehouseColumn {
        name: "legal_dong_json",
        logical_type: "string",
        required: false,
    },
    // The 도로명주소 that stand on the parcel, by its 대표지번 or a 관련지번, as a JSON list; empty
    // when none does. Nullable so the column reaches the production table without a backfill.
    LakehouseColumn {
        name: "road_addresses_json",
        logical_type: "string",
        required: false,
    },
    // The parcel's place, decided once at the build by the one resolver (`place_id_join`): the by-PNU bake keys its packs by it. Null for a PNU the
    // bridge does not place.
    LakehouseColumn {
        name: "place_id",
        logical_type: "string",
        required: false,
    },
    // The resolver's columns beside the id (`place_id_join::fill_place_units`).
    LakehouseColumn {
        name: "place_unit",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "place_code_until",
        logical_type: "string",
        required: false,
    },
    // Deterministic SHA-256 of the content columns only, lineage excluded.
    // The daily delta job compares this fingerprint across snapshots to name the parcels
    // whose serving documents must be re-baked.
    LakehouseColumn {
        name: "row_digest",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "source_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "published_at_utc",
        logical_type: "string",
        required: true,
    },
];

/// Gold projection for the parcel by-PNU serving bake.
pub const GOLD_PARCEL_PANEL: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.parcel_panel"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["pnu"]),
        // Its versions table since its build moved to AWS (B5 W136), the parcel profile, the
        // word of the industrial complex profile (owner 12-10).
        twin: Some("gold.parcel_profile"),
    },
    columns: GOLD_PARCEL_PANEL_COLUMNS,
    // Follows the canonical parcel table it projects: the snapshot the rows were built from.
    partition_spec: &["source_snapshot_id"],
    sort_order: &["pnu"],
    write_distribution: LakehouseWriteDistribution::Range,
    quality_gates: &[
        "one row per pnu",
        "pnu matches the cadastral grammar",
        "land_right_total is non-negative",
        "published_at_utc is present",
        "row_digest is the sha256 of the content columns only",
        "a section attached through the lineage names its path in attached_via_json",
    ],
    // 여러 silver 표를 조인해 파생. 생산자가 overwrite 로 돌아 덮어쓴다.
    load: LakehouseLoadUnit::Derived,
};
