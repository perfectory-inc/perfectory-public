//! The tables a run may touch (root ADR-0624 A1, W109f): its job's pipeline-graph edges, generated into the run's
//! environment as one comma list, and enforced where every table load of this client passes (`load_table_response`).
//!
//! A load's code read tables its job's edges did not name (the parcel placement read the 법정동 code tables, the
//! parcels and the building titles; the HUB exports the 시군구 crosswalk), so a Lakekeeper switch that the generator
//! judged safe could leave a running reader of the old catalog's frozen copy. With the list a read the graph does not
//! declare fails its first run instead; on the Lakekeeper catalog the lane's grants, generated from the same edges,
//! refuse it as well. Unset, nothing is enforced (an operator's tool, a test); set, even to nothing, it is the whole
//! list.

use std::collections::BTreeSet;

use lakehouse_domain::LakehouseError;

/// The variable the list arrives in.
pub const ALLOWED_TABLES_ENV: &str = "FOUNDATION_PLATFORM_LAKEHOUSE_TABLES";

/// The run's list of tables, or none.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AllowedTables(Option<BTreeSet<String>>);

impl AllowedTables {
    /// The list the process environment holds.
    #[must_use]
    pub fn from_env() -> Self {
        Self::parse(std::env::var(ALLOWED_TABLES_ENV).ok().as_deref())
    }

    /// A list from its variable's value: `None` is no list; any value, an empty one too, is the whole list.
    #[must_use]
    pub fn parse(value: Option<&str>) -> Self {
        Self(value.map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|table| !table.is_empty())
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
        assert!(list.check("silver.parcel_boundaries").is_err());
    }

    #[test]
    fn an_empty_list_is_a_list() {
        assert!(AllowedTables::parse(Some("")).check("silver.a").is_err());
    }
}
