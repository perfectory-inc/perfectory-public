//! Where a build reads its inputs: each table of the lakehouse at the snapshot its run pinned, or the
//! tables a test holds itself.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{
    LakehouseTableContract, CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE,
};

use crate::duckdb_parquet_stage::{no_rows_of, with_contract_columns};

/// The version of the rows this module reads.
///
/// Raise it in the change that changes which rows a build is given. Every lane whose code reaches
/// this module counts it in its code version, so Dagster re-runs them.
pub const CODE_VERSION: &str = "1";

/// Whether `text` is safe to write into SQL as a literal or a name part.
pub(crate) fn is_plain(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'))
}

/// The snapshot each input is read at, by table name.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct InputPins(pub BTreeMap<String, i64>);

impl InputPins {
    /// The pin of `table`.
    ///
    /// # Errors
    /// Returns an error when `table` is not pinned.
    pub fn of(&self, table: &str) -> anyhow::Result<i64> {
        self.0
            .get(table)
            .copied()
            .with_context(|| format!("the run has no pin for {table}"))
    }
}

/// Where the build reads each input: a table reference for `DuckDB`.
pub enum Source<'a> {
    /// The lakehouse attached as `catalog`, each table at its pin.
    Pinned {
        /// The attached catalog's name.
        catalog: &'a str,
        /// The snapshot of each input.
        pins: &'a InputPins,
    },
    /// Tables of the connection itself, named `<namespace>_<table>` (the tests' inputs).
    Local,
}

impl Source<'_> {
    /// Whether nothing was written to `table` yet, as far as the run knows: a table born empty it holds no pin of.
    ///
    /// A build leaves one out of its pins only while it holds no commit (`gold_versions_commit::input_pins`), so the
    /// base side of the next build knows by the missing pin that its base read no row, whichever snapshot of the table's
    /// current rows this run pinned.
    fn unwritten(&self, table: &str) -> bool {
        matches!(self, Self::Pinned { pins, .. } if !pins.0.contains_key(table))
            && lakehouse_domain::lakehouse::BORN_EMPTY_TABLES.contains(&table)
    }

    /// The reference `DuckDB` reads `table` through: no row of a table nothing was written to yet.
    ///
    /// # Errors
    /// Returns an error when the catalog is not a plain identifier or `table` is not pinned.
    pub fn of(&self, table: &str) -> anyhow::Result<String> {
        ensure!(
            table.split('.').count() == 2
                && table
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.'),
            "{table} is not namespace.table"
        );
        match self {
            Self::Pinned { catalog, pins } => {
                ensure!(
                    !catalog.is_empty()
                        && catalog
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
                    "the catalog must be a plain identifier"
                );
                if self.unwritten(table) {
                    let contract =
                        lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(
                            table,
                        );
                    return no_rows_of(contract.context("no contract names the table")?);
                }
                Ok(crate::duckdb_parquet_stage::table_at_in(
                    catalog,
                    table,
                    lakehouse_infrastructure::SnapshotPin::tagged(
                        pins.of(table)?,
                        lakehouse_infrastructure::reader_tag!("foundation-gold-input-"),
                    ),
                )?)
            }
            Self::Local => Ok(table.replace('.', "_")),
        }
    }

    /// The reference `DuckDB` reads `table` through for its current rows: its current table at the
    /// snapshot the run pinned beside the table's (under the current table's
    /// name, where it stood at the table's pin), else the table at its pin ([`Self::of`]) when it
    /// keeps no versions per key.
    ///
    /// The contract's rule over either is the table's current rows: a current table holds one row
    /// per key (every row tied newest, where the rule keeps ties) and no removal, so the rule keeps
    /// all of it. A versioned table is never read by its rule over its history (fail-closed,
    /// coordinator 2026-12-18): the run pinned its current table, or it was held before it read
    /// (`gold_versions_commit::current_pins`).
    ///
    /// # Errors
    /// As [`Self::of`], and refuses a versioned table whose current table the run did not pin.
    pub fn current(&self, table: &str) -> anyhow::Result<String> {
        if let Self::Pinned { catalog, pins } = self {
            let current =
                lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(table)
                    .and_then(LakehouseTableContract::current_table)
                    .filter(|_| !self.unwritten(table));
            if let Some(current) = current {
                let name = current.table_name.as_str();
                let snapshot = pins.0.get(name).with_context(|| {
                    format!("current-table-unbuilt {name}: the run pinned no snapshot of it, and {table}'s history is not read in its place")
                })?;
                return crate::duckdb_parquet_stage::table_at_in(
                    catalog,
                    name,
                    // The snapshot the current table's last follow left, resolved by this run a
                    // moment before (`IcebergRestCatalog::load_current_pin`).
                    lakehouse_infrastructure::SnapshotPin::head(*snapshot),
                );
            }
        }
        self.of(table)
    }

    /// The current rows of `contract`'s table as SQL text, projecting `columns` among the keys
    /// `filter` keeps: the rows of its current table as they are, or its rule over a table read
    /// without one. A column the table gained after the pinned snapshot reads as NULL.
    ///
    /// # Errors
    /// As [`Self::current`], and refuses a table that keeps no versions per key.
    pub fn current_rows_sql(
        &self,
        connection: &Connection,
        contract: &LakehouseTableContract,
        columns: &[&str],
        filter: &str,
    ) -> anyhow::Result<String> {
        let table = contract.table_name.as_str();
        let rule = contract
            .current_rows_sql_template()
            .with_context(|| format!("{table} keeps no versions per key"))?;
        let read = with_contract_columns(connection, contract, &self.current(table)?)?;
        Ok(match self {
            // `current` read the current table: it refuses the history in its place.
            Self::Pinned { .. } => contract.current_table_rows_sql(&read, columns, filter),
            Self::Local => rule
                .replace(CURRENT_ROWS_COLUMNS, &columns.join(", "))
                .replace(CURRENT_ROWS_FILTER, filter)
                .replace(CURRENT_ROWS_SOURCE, &read),
        })
    }
}

#[cfg(test)]
mod tests {
    use lakehouse_domain::SILVER_PUBLIC_CLOSING;

    use super::*;

    /// How many rows a run that pinned `pins` finds closed.
    fn closed(pins: &[(&str, i64)]) -> anyhow::Result<i64> {
        let connection = crate::duckdb_parquet_stage::open_engine(None, None)?;
        let pins = InputPins(
            pins.iter()
                .map(|(table, snapshot)| ((*table).to_owned(), *snapshot))
                .collect(),
        );
        let source = Source::Pinned {
            catalog: "lakehouse",
            pins: &pins,
        };
        let columns: Vec<&str> = SILVER_PUBLIC_CLOSING
            .columns
            .iter()
            .map(|column| column.name)
            .collect();
        let rows =
            source.current_rows_sql(&connection, &SILVER_PUBLIC_CLOSING, &columns, "TRUE")?;
        Ok(
            connection.query_row(&format!("SELECT count(*) FROM ({rows})"), [], |row| {
                row.get(0)
            })?,
        )
    }

    #[test]
    fn a_table_born_empty_holds_no_row_until_it_is_pinned() -> anyhow::Result<()> {
        let table = SILVER_PUBLIC_CLOSING.table_name.as_str();
        let current = SILVER_PUBLIC_CLOSING
            .current_table()
            .context("the closings keep a current table")?
            .table_name;
        assert_eq!(closed(&[])?, 0);
        // The base side of the build after the first closing: its base pinned none, the run pinned its current rows.
        assert_eq!(closed(&[(current.as_str(), 7)])?, 0);
        // A pinned table is read, and nothing stands in for the current rows it lacks.
        let refused = closed(&[(table, 7)]).err().context("read as empty")?;
        assert!(format!("{refused:#}").contains("current-table-unbuilt"));
        let refused = Source::Pinned {
            catalog: "lakehouse",
            pins: &InputPins::default(),
        }
        .of("silver.court_auction_item");
        assert!(refused.is_err(), "any other table without a pin is refused");
        Ok(())
    }
}
