//! The tables whose readers move together, and which of them carries the mark of all.
//!
//! A lane writes its tables one commit at a time, so readers follow one mark, a property of one table, set after every
//! table of the lane stands (`lakehouse-infrastructure` `iceberg_rest_catalog/release.rs`). Which tables one lane writes
//! is the pipeline's to say: `config/table-releases.v1.json`, generated from the lanes' declared writes
//! (`scripts/catalog/declared_definitions.py` `table_releases`), never committed.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use crate::{LakehouseError, TableName, CURRENT_TABLE_SUFFIX};

const TABLE_RELEASES: &str = include_str!("../../../../config/table-releases.v1.json");

/// The property a set's first table ([`released_with`]) carries the release mark in.
pub const RELEASE_PROPERTY: &str = "foundation.release";

#[derive(Deserialize)]
struct Declared {
    /// The table that carries the mark -> the ones released with it.
    releases: BTreeMap<String, Vec<String>>,
}

fn declared() -> Result<&'static [Vec<TableName>], LakehouseError> {
    static SETS: OnceLock<Result<Vec<Vec<TableName>>, String>> = OnceLock::new();
    SETS.get_or_init(|| {
        let declared: Declared = serde_json::from_str(TABLE_RELEASES).map_err(|error| {
            format!("config/table-releases.v1.json does not parse (run declared_definitions.py generate): {error}")
        })?;
        declared
            .releases
            .into_iter()
            .map(|(first, others)| {
                std::iter::once(first)
                    .chain(others)
                    .map(|name| {
                        TableName::known(&name)
                            .ok_or_else(|| format!("config/table-releases.v1.json: {name} is no contract's table"))
                    })
                    .collect()
            })
            .collect()
    })
    .as_deref()
    .map_err(|reason| LakehouseError::InvalidContract(reason.clone()))
}

/// The tables released together with `table`, the one that carries their mark first.
///
/// `table` alone when its lane writes no other. A current table (`<table>__current`) is released with the table whose
/// rows it holds and is answered for by it.
///
/// # Errors
/// [`LakehouseError::InvalidContract`] when the generated sets do not parse or name a table no contract declares.
pub fn released_with(table: TableName) -> Result<Vec<TableName>, LakehouseError> {
    let table = history_of(table);
    Ok(declared()?
        .iter()
        .find(|set| set.contains(&table))
        .cloned()
        .unwrap_or_else(|| vec![table]))
}

/// The table whose current rows `table` holds, for a current table's name; `table` itself for any other.
#[must_use]
pub fn history_of(table: TableName) -> TableName {
    table
        .as_str()
        .strip_suffix(CURRENT_TABLE_SUFFIX)
        .and_then(TableName::known)
        .unwrap_or(table)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{declared, history_of, released_with};
    use crate::{current_tables, GOLD_PLACE_ID_BRIDGE, GOLD_PLACE_ID_REGISTRY, GOLD_PLACE_NUMBER};

    #[test]
    fn the_tables_of_one_lane_are_one_set_whichever_is_asked() -> Result<(), crate::LakehouseError>
    {
        let places = vec![
            GOLD_PLACE_ID_BRIDGE.table_name,
            GOLD_PLACE_ID_REGISTRY.table_name,
            GOLD_PLACE_NUMBER.table_name,
        ];
        for table in &places {
            assert_eq!(released_with(*table)?, places);
        }
        Ok(())
    }

    #[test]
    fn a_table_is_in_one_set_and_no_set_names_a_current_table() -> Result<(), crate::LakehouseError>
    {
        let mut seen = BTreeSet::new();
        for set in declared()? {
            assert!(set.len() > 1, "{set:?}");
            for table in set {
                assert!(seen.insert(*table), "{table} is in two sets");
                assert_eq!(history_of(*table), *table);
            }
        }
        Ok(())
    }

    #[test]
    fn a_current_table_is_answered_for_by_the_table_whose_rows_it_holds(
    ) -> Result<(), crate::LakehouseError> {
        for current in current_tables() {
            let history = history_of(current.table_name);
            assert_ne!(history, current.table_name);
            assert_eq!(released_with(current.table_name)?, released_with(history)?);
        }
        Ok(())
    }
}
