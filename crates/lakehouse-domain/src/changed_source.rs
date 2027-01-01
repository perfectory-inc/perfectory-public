//! The tables whose collected source another one took the place of.
//!
//! A rebuild loads a table's history again and loses no edition of it (`lakehouse-infrastructure` `rebuild.rs`). An
//! edition of a source the table no longer reads is never loaded again: the table says so here, and only here.

use crate::TableName;

/// A table's source and the one that took its place. An edition is `<source>:<vintage>`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChangedSource {
    /// The table.
    pub table_name: TableName,
    /// The source the table read before, as its editions name it.
    pub from: &'static str,
    /// The source it reads since.
    pub to: &'static str,
}

const CHANGED_SOURCES: &[ChangedSource] = &[
    // The electronic map lacked the addresses with no building shape, and wrote a row a building.
    ChangedSource {
        table_name: crate::SILVER_JUSO_ROAD_ADDRESS.table_name,
        from: "jusogokr-electronic-map-base",
        to: "jusogokr-road-address-korean-full",
    },
];

impl ChangedSource {
    /// The change of `table`'s source, if it had one.
    #[must_use]
    pub fn of(table: TableName) -> Option<&'static Self> {
        CHANGED_SOURCES
            .iter()
            .find(|changed| changed.table_name == table)
    }

    /// Whether `edition` is one of the source the table read before.
    #[must_use]
    pub fn left(&self, edition: &str) -> bool {
        source_of(edition) == Some(self.from)
    }

    /// Whether `edition` is one of the source the table reads since.
    #[must_use]
    pub fn reads(&self, edition: &str) -> bool {
        source_of(edition) == Some(self.to)
    }
}

fn source_of(edition: &str) -> Option<&str> {
    edition.split_once(':').map(|(source, _)| source)
}
