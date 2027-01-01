//! The industrial-complex catalog its readers read since its takeover:
//! the current rows of `gold.industrial_complex_profile`, by the contract's rule.
//!
//! The canonical load and the profile export read it the way they read every Gold table, through
//! the frozen snapshot reader (open question 1: both move to `DuckDB` together with
//! that reader's removal), and take its current rows here, once.

use lakehouse_domain::GOLD_INDUSTRIAL_COMPLEX_PROFILE;
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::gold_versions_support::contract;

/// The table the catalog is read from.
pub(crate) const CATALOG_VERSIONS: &str = GOLD_INDUSTRIAL_COMPLEX_PROFILE.table_name.as_str();

/// The current rows among `rows` (a snapshot of [`CATALOG_VERSIONS`]), each with only the columns
/// that say something of the complex: the row digest, the version and the removal marker a commit
/// adds are not its content, so a profile's content hash does not move with them.
pub(crate) fn current_rows(
    rows: &[JsonMap<String, JsonValue>],
) -> anyhow::Result<Vec<JsonMap<String, JsonValue>>> {
    let current = contract(CATALOG_VERSIONS)?.current_rows(rows)?;
    Ok(current
        .into_iter()
        .map(|row| {
            GOLD_INDUSTRIAL_COMPLEX_PROFILE
                .columns
                .iter()
                .filter_map(|column| {
                    row.get(column.name)
                        .map(|value| (column.name.to_owned(), value.clone()))
                })
                .collect()
        })
        .collect())
}

/// The catalog's snapshot table contract, for the snapshot reader.
pub(crate) fn versions_contract(
) -> anyhow::Result<&'static lakehouse_domain::LakehouseTableContract> {
    contract(CATALOG_VERSIONS)
}
