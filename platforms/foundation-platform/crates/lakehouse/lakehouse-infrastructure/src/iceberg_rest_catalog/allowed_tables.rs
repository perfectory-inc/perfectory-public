//! The tables a run may touch (root ADR-0624 A1, W109f): its job's pipeline-graph edges, generated into the run's
//! environment as one comma list, and enforced where every table load of this client passes (`load_table_response`).
//!
//! A load's code read tables its job's edges did not name (the parcel placement read the 법정동 code tables, the
//! parcels and the building titles; the HUB exports the 시군구 crosswalk), so a Lakekeeper switch that the generator
//! judged safe could leave a running reader of the old catalog's frozen copy. With the list a read the graph does not
//! declare fails its first run instead; on the Lakekeeper catalog the lane's grants, generated from the same edges,
//! refuse it as well. Unset, nothing is enforced (an operator's tool, a test); set, it is the whole list, and a job
//! whose edges name no table has the list [`NO_TABLES`] (a blank value is refused like any setting's, W126f).

use std::collections::BTreeSet;

use foundation_shared_kernel::settings::{self, non_blank};
use lakehouse_domain::LakehouseError;

/// The variable the list arrives in.
pub const ALLOWED_TABLES_ENV: &str = foundation_shared_kernel::settings::names::LAKEHOUSE_TABLES;

/// The list that names no table. A table is always `<namespace>.<name>`, so the word is never one.
pub const NO_TABLES: &str = "none";

/// The run's list of tables as a setting (`foundation_shared_kernel::settings`).
#[derive(clap::Args, Clone, Debug, Default, Eq, PartialEq)]
pub struct AllowedTablesSetting {
    /// The tables, comma separated, or `none`.
    #[arg(long = "lakehouse-tables", env = ALLOWED_TABLES_ENV, value_parser = non_blank)]
    pub tables: Option<String>,
}

impl AllowedTablesSetting {
    /// The list this setting holds.
    #[must_use]
    pub fn allowed(&self) -> AllowedTables {
        AllowedTables::parse(self.tables.as_deref())
    }
}

/// The run's list of tables, or none.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AllowedTables(Option<BTreeSet<String>>);

impl AllowedTables {
    /// The list the process environment holds ([`AllowedTablesSetting`]).
    ///
    /// # Errors
    /// `LakehouseError::InvalidContract` when the variable is set and blank.
    pub fn from_env() -> Result<Self, LakehouseError> {
        settings::from_env::<AllowedTablesSetting>()
            .map(|setting| setting.allowed())
            .map_err(|error| LakehouseError::InvalidContract(settings::refusal(&error)))
    }

    /// A list from its variable's value: `None` is no list; any value is the whole list, [`NO_TABLES`] (or nothing)
    /// one that names no table.
    #[must_use]
    pub fn parse(value: Option<&str>) -> Self {
        Self(value.map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|table| !table.is_empty() && *table != NO_TABLES)
                .map(str::to_owned)
                .collect()
        }))
    }

    /// Refuses `table` when a list is set and does not name it.
    ///
    /// # Errors
    /// `LakehouseError::InvalidContract` naming the table and the variable.
    pub fn check(&self, table: &str) -> Result<(), LakehouseError> {
        match &self.0 {
            Some(allowed) if !allowed.contains(table) => Err(LakehouseError::InvalidContract(format!(
                "{table} is not a table this run's job names in the pipeline graph ({ALLOWED_TABLES_ENV}); \
                 add the edge to the job's definition (root ADR-0624 A1)"
            ))),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AllowedTables;

    #[test]
    fn no_list_allows_every_table_and_a_list_only_its_own() {
        assert!(AllowedTables::parse(None).check("silver.a").is_ok());
        let list = AllowedTables::parse(Some("silver.a, reference.b"));
        assert!(list.check("silver.a").is_ok());
        assert!(list.check("reference.b").is_ok());
        assert!(list.check("silver.parcel_boundary").is_err());
    }

    #[test]
    fn a_list_of_no_table_is_a_list() {
        assert!(AllowedTables::parse(Some("none"))
            .check("silver.a")
            .is_err());
        assert!(AllowedTables::parse(Some("")).check("silver.a").is_err());
    }
}
