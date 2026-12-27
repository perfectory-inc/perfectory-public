//! A versioned table's current table, `<table>__current` (SSOT item 2).
//!
//! A [`LakehouseRowVersions::LatestPerKey`](super::LakehouseRowVersions::LatestPerKey) table keeps
//! every version of a key, and the contract's rule picks the current ones. Its current table holds
//! the rows the rule picks, kept by the commit that appends the versions for the keys it touched,
//! so a reader reads them and never ranks the history again. It is the parent's companion
//! (`__current`): the same columns and layout, made by the reconciler from
//! this contract, written by the parent's lane.

use super::{
    industrial_complex_lakehouse_contracts, LakehouseTableContract, GOLD_NUMBER_WITHOUT_PLACE,
    SILVER_LEGAL_DONG_CODE_CURRENT,
};
use crate::TableName;

/// The companion role of a current table: `<table>__current`.
pub const CURRENT_TABLE_SUFFIX: &str = "__current";

/// The property of a current table that names the snapshot of its parent its rows stand at.
///
/// The commit that follows the parent sets it, and a reader pins the current table
/// only where it stands at the snapshot the reader pins the parent to.
pub const CURRENT_OF_PROPERTY: &str = "foundation.current-of-snapshot";

/// The property of a current table that names its own snapshot the follow left.
///
/// Set with [`CURRENT_OF_PROPERTY`] in one commit: a reader pins exactly that snapshot, so a
/// follow that has written its rows and not yet marked them is never read as the older parent's.
pub const CURRENT_SNAPSHOT_PROPERTY: &str = "foundation.current-snapshot";

/// The snapshot summary field that names the edition a commit set between ones the table held.
///
/// Its rows are outranked by the ones held, and the commit is refused where they would not be: no current row changes,
/// so a reader's pin, a current table and the table's data version stay where they stood, as over a compaction.
pub const PAST_EDITION_PROPERTY: &str = "foundation.past-edition";

/// The current tables kept: one per versioned table.
///
/// Every [`LakehouseRowVersions::LatestPerKey`](super::LakehouseRowVersions::LatestPerKey) contract
/// keeps one, its parent's contract under the companion name. Generated from the contracts, never listed: a table
/// that starts keeping versions per key keeps a current table from the same deploy.
#[must_use]
pub fn current_tables() -> &'static [LakehouseTableContract] {
    static ALL: std::sync::OnceLock<Vec<LakehouseTableContract>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        industrial_complex_lakehouse_contracts()
            .iter()
            .filter(|contract| contract.current_row_latest().is_some())
            .map(|parent| {
                // One name per versioned table, made once per process (the list is a static).
                let name: &'static str = Box::leak(
                    format!("{}{CURRENT_TABLE_SUFFIX}", parent.table_name).into_boxed_str(),
                );
                current_of(parent, TableName::new(name))
            })
            .collect()
    })
}

/// A current table computed from other tables.
///
/// The interface: a `DuckDB` batch the publisher holds by name, which reads each input at the head it is
/// pinned to (`{<input>}`) and the run's day (`{today}`, KST `YYYYMMDD`), and leaves its rows in
/// `result`. Its own lane (`run-computed-current-table`) replaces its rows when an input head moved,
/// or the day where the batch reads it; no other writer computes it.
#[derive(Clone, Copy, Debug)]
pub struct ComputedCurrentTable {
    /// The table.
    pub contract: &'static LakehouseTableContract,
    /// The tables it reads.
    pub inputs: &'static [crate::TableName],
    /// The batch's name.
    pub compute: &'static str,
    /// The table the batch leaves.
    pub result: &'static str,
    /// Whether the batch reads `{today}`: only then do its rows move with the day.
    pub follows_day: bool,
    /// A column whose rows the run counts by 시도 and value, in its log.
    pub counted_by: Option<&'static str>,
}

/// The computed current tables. Each is its own Dagster asset, its lane's one table (owner
/// 2026-12-17): it starts when an input moves and, where it follows the day, when that moves
/// ([`COMPUTED_DAY_CRON`]).
pub const COMPUTED_CURRENT_TABLES: &[ComputedCurrentTable] = &[
    ComputedCurrentTable {
        contract: &SILVER_LEGAL_DONG_CODE_CURRENT,
        inputs: &[crate::REFERENCE_LEGAL_DONG_CODE_CHANGE.table_name],
        compute: "legal_dong_code_current",
        result: "code_current",
        follows_day: true,
        counted_by: None,
    },
    ComputedCurrentTable {
        contract: &GOLD_NUMBER_WITHOUT_PLACE,
        inputs: &[
            TableName::new("gold.place_id_bridge__current"),
            TableName::new("silver.land_forest_ledger__current"),
            TableName::new("silver.building_register_title__current"),
            TableName::new("silver.building_register_unit__current"),
        ],
        compute: "number_without_place",
        result: "number_without_place",
        follows_day: false,
        counted_by: Some("reason"),
    },
];

/// When `{today}` moves: midnight in Korea (KST, UTC+9, no daylight saving).
///
/// The contract artifact exports it with a table that follows the day, and its lane's beat points there.
pub const COMPUTED_DAY_CRON: &str = "0 0 * * *";
/// The time zone of [`COMPUTED_DAY_CRON`].
pub const COMPUTED_DAY_TIMEZONE: &str = "Asia/Seoul";

/// `parent`'s contract under `name`: the same columns, rule and layout.
const fn current_of(parent: &LakehouseTableContract, name: TableName) -> LakehouseTableContract {
    LakehouseTableContract {
        table_name: name,
        ..*parent
    }
}

impl LakehouseTableContract {
    /// This table's computation, when it is a computed current table.
    #[must_use]
    pub fn computed_current_table(&self) -> Option<&'static ComputedCurrentTable> {
        COMPUTED_CURRENT_TABLES
            .iter()
            .find(|computed| computed.contract.table_name == self.table_name)
    }

    /// The contract of this table's current table, when it keeps one ([`current_tables`]).
    #[must_use]
    pub fn current_table(&self) -> Option<&'static Self> {
        self.current_row_latest()?;
        let name = self.table_name.as_str();
        current_tables().iter().find(|current| {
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
    #[allow(clippy::panic)] // A test says which table broke the rule by failing on it.
    fn every_current_table_is_the_companion_of_a_versioned_table() {
        for contract in industrial_complex_lakehouse_contracts() {
            assert_eq!(
                contract.current_table().is_some(),
                contract.current_row_latest().is_some(),
                "{}: a versioned table keeps a current table, and only one",
                contract.table_name
            );
        }
        for current in current_tables() {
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
