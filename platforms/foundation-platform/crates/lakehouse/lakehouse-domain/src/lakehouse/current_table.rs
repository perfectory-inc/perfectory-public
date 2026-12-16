//! A versioned table's current table, `<table>__current` (root ADR-0656, SSOT item 2).
//!
//! A [`LakehouseRowVersions::LatestPerKey`](super::LakehouseRowVersions::LatestPerKey) table keeps
//! every version of a key, and the contract's rule picks the current ones. Its current table holds
//! the rows the rule picks, kept by the commit that appends the versions for the keys it touched,
//! so a reader reads them and never ranks the history again. It is the parent's companion
//! (`__current`, root ADR-0626 rule 7): the same columns and layout, made by the reconciler from
//! this contract, written by the parent's lane.

use super::{LakehouseTableContract, SILVER_LAND_USE_PLAN};
use crate::TableName;

/// The companion role of a current table: `<table>__current`.
pub const CURRENT_TABLE_SUFFIX: &str = "__current";

/// The current tables kept, each its parent's contract under the companion name.
///
/// temporary (root ADR-0656 §shadow): one table while its rows are compared with the rule's answer;
/// at the switch every `LatestPerKey` table keeps one and this list is generated from them.
pub const CURRENT_TABLES: &[LakehouseTableContract] = &[current_of(
    &SILVER_LAND_USE_PLAN,
    TableName::new("silver.land_use_plan__current"),
)];

/// `parent`'s contract under `name`: the same columns, rule and layout.
const fn current_of(parent: &LakehouseTableContract, name: TableName) -> LakehouseTableContract {
    LakehouseTableContract {
        table_name: name,
        ..*parent
    }
}

impl LakehouseTableContract {
    /// The contract of this table's current table, when it keeps one ([`CURRENT_TABLES`]).
    #[must_use]
    pub fn current_table(&self) -> Option<&'static Self> {
        self.current_row_latest()?;
        let name = self.table_name.as_str();
        CURRENT_TABLES.iter().find(|current| {
            current
                .table_name
                .as_str()
                .strip_suffix(CURRENT_TABLE_SUFFIX)
                .is_some_and(|parent| parent == name)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lakehouse::industrial_complex_lakehouse_contracts;

    #[test]
    fn every_current_table_is_the_companion_of_a_versioned_table() {
        for current in CURRENT_TABLES {
            let name = current.table_name.as_str();
            let parent_name = name
                .strip_suffix(CURRENT_TABLE_SUFFIX)
                .unwrap_or_else(|| panic!("{name} is not named <table>{CURRENT_TABLE_SUFFIX}"));
            let parent = industrial_complex_lakehouse_contracts()
                .iter()
                .find(|contract| contract.table_name == parent_name)
                .unwrap_or_else(|| panic!("{name}: no contract declares {parent_name}"));
            assert!(
                parent.current_row_latest().is_some(),
                "{parent_name} keeps no versions per key"
            );
            assert_eq!(
                parent.current_table().map(|c| c.table_name),
                Some(current.table_name)
            );
            assert_eq!(current.columns, parent.columns);
            assert_eq!(current.partition_spec, parent.partition_spec);
        }
    }
}
