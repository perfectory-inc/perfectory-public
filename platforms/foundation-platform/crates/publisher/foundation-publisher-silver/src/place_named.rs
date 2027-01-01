//! Every place an address names, for a reader that asks which 법정동 it is about and not which lot it is.
//!
//! [`load`] gives a connection `place_named(<a list of addresses>)` (`place_named/named.sql`), which an SQL calls over
//! its own rows. The names it reads by are those of [`crate::place_identity_stage`].

use anyhow::Context;
use duckdb::Connection;

use crate::place_identity_stage::reference_from_current;

/// The version of what this module reads in an address: raise it in the change that changes an answer.
pub const CODE_VERSION: &str = "1";

/// `place_named` as [`reads_only`](crate::dataset_stage::reads_only) names it.
pub(crate) const NAMED: &str = "place_named()";

/// The columns of the 법정동 code table's newest rows [`load`] reads.
pub const NAME_COLUMNS: [&str; 5] = [
    "region_cd",
    "full_name",
    "status",
    "created_date",
    "abolished_date",
];

/// Gives `connection` `place_named`.
///
/// `names` is a relation of [`NAME_COLUMNS`], `current` one of `silver.legal_dong_code_current`'s rows.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn load(connection: &Connection, names: &str, current: &str) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE place_dong_names AS SELECT * FROM {names};"
    ))?;
    let codes = include_str!("place_named/codes.sql").replace("@current@", current);
    reference_from_current(connection, &format!("({codes})"))?;
    connection
        .execute_batch(include_str!("place_named/named.sql"))
        .context("DuckDB failed to make place_named")
}

#[cfg(test)]
mod tests;
