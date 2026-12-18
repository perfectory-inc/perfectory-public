//! The filter attributes of each current place with a parcel, one row a parcel (root ADR-0655 E1,
//! ADR-0658).
//!
//! `gold.place_filter_attribute` holds what the place list, its count and the parcel tiles filter
//! on: the columns the filter catalog's `places` section names (`config/filter-catalog.contract.json`,
//! each property's `x-filter.column`; a test holds the two equal), with the parcel's place id. A
//! build reads the parcel profile, the building profile and the 실거래 Gold at their heads, and the
//! shared Gold versions driver appends the parcels whose digest moved and a removal marker for one
//! that left. Born as a table of appended row versions under its own name (root ADR-0626 rule 7):
//! nothing is replaced. Its name is singular, the noun of one row (rule 7), where ADR-0655 spells it
//! `place_filter_attributes`.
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

const PLACE_FILTER_ATTRIBUTE_COLUMNS: &[LakehouseColumn] = &[
    column("pnu", "string", true),
    // The parcel's place (`place_id_join`, root ADR-0646): a parcel the bridge places nowhere has no
    // row.
    column("place_id", "string", true),
    column("jimok", "string", false),
    column("area", "double", false),
    column("zone", "string", false),
    column("price", "long", false),
    column("last_trade_ym", "string", false),
    column("has_building", "boolean", true),
    // The resolver's columns beside the id (`place_id_join::fill_place_units`, ADR-0646 §6.3).
    column("place_unit", "string", false),
    column("place_code_until", "string", false),
    column("row_digest", "string", true),
    column("source_snapshot_id", "string", true),
    column("published_at_utc", "string", true),
];

/// The filter attributes of the current places (root ADR-0655 E1).
///
/// Keyed by the PNU as every table the shared driver cuts by 시도 (its key ranges and partition are
/// the PNU's); a row carries its place id, and a parcel the bridge places nowhere has none.
pub const GOLD_PLACE_FILTER_ATTRIBUTE: LakehouseTableContract = LakehouseTableContract {
    table_name: crate::TableName::new("gold.place_filter_attribute"),
    layer: LakehouseLayer::Gold,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Projection,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Replaced {
        key: LakehouseRowKey::Columns(&["pnu"]),
        twin: Some("gold.place_filter_attribute"),
    },
    columns: PLACE_FILTER_ATTRIBUTE_COLUMNS,
    partition_spec: &[],
    sort_order: &["pnu"],
    write_distribution: LakehouseWriteDistribution::Range,
    quality_gates: &[
        "one row per pnu",
        "pnu matches the cadastral grammar",
        "place_id is present",
    ],
    load: LakehouseLoadUnit::Derived,
};

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// The filter catalog is the one list of the table's attributes (root ADR-0655 decision 4): its
    /// `places` properties name their columns, and the table holds those and only those beside the
    /// place, the resolver's columns, the digest and the stamps.
    #[test]
    fn the_attributes_are_the_filter_catalog_s_columns() -> Result<(), Box<dyn std::error::Error>> {
        let catalog: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../config/filter-catalog.contract.json"
        ))?;
        let named: BTreeSet<&str> = catalog["places"]["properties"]
            .as_object()
            .ok_or("the catalog has no places properties")?
            .values()
            .map(|property| property["x-filter"]["column"].as_str())
            .collect::<Option<_>>()
            .ok_or("a places property names no x-filter column")?;
        let held: BTreeSet<&str> = PLACE_FILTER_ATTRIBUTE_COLUMNS
            .iter()
            .map(|column| column.name)
            .filter(|name| {
                ![
                    "place_id",
                    "place_unit",
                    "place_code_until",
                    "row_digest",
                    "source_snapshot_id",
                    "published_at_utc",
                ]
                .contains(name)
            })
            .collect();
        assert_eq!(held, named);
        Ok(())
    }
}
