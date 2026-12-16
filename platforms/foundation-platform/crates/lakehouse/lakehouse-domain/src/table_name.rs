//! A lakehouse table's fully qualified name, made only by the table contracts of this crate.

use std::borrow::Borrow;
use std::fmt;
use std::ops::Deref;

/// A lakehouse table's fully qualified name (`silver.x`, `gold.y`).
///
/// Only this crate makes one: each table contract names its table once, and every other crate takes the name from
/// the contract (its `table_name`), so a name typed by hand elsewhere does not compile and a renamed or split table
/// fails at build, not at run time as an `AllowedTables` refusal (root SSOT program item 6, W147, 2026-12-16). A name
/// read from data (an environment value, a config file) becomes one only through [`TableName::known`], which answers
/// the contract's name or nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub struct TableName(&'static str);

impl TableName {
    /// The name a table contract of this crate declares.
    pub(crate) const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// A name no contract declares, for a test's own fixture contract only (feature `fixtures`, which only
    /// dev-dependencies turn on).
    #[cfg(any(test, feature = "fixtures"))]
    #[must_use]
    pub const fn fixture(name: &'static str) -> Self {
        Self(name)
    }

    /// The contract's table of that fully qualified name, if a contract declares one.
    #[must_use]
    pub fn known(name: &str) -> Option<Self> {
        crate::lakehouse::industrial_complex_lakehouse_contract_by_table_name(name)
            .map(|contract| contract.table_name)
    }

    /// The fully qualified name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

/// The dev rig's smoke table (T8).
///
/// The catalog writes check's own synthetic table, no contract's, the one place root ADR-0626 rule 7
/// lets it live (`foundation-outbox-publisher` `lakehouse_catalog_writes_check`).
pub const CATALOG_WRITES_CHECK_SMOKE: TableName =
    TableName::new("silver.catalog_writes_check_smoke");

impl Deref for TableName {
    type Target = str;

    fn deref(&self) -> &str {
        self.0
    }
}

impl AsRef<str> for TableName {
    fn as_ref(&self) -> &str {
        self.0
    }
}

impl Borrow<str> for TableName {
    fn borrow(&self) -> &str {
        self.0
    }
}

impl fmt::Display for TableName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl PartialEq<str> for TableName {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for TableName {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl PartialEq<TableName> for &str {
    fn eq(&self, other: &TableName) -> bool {
        *self == other.0
    }
}

impl PartialEq<TableName> for str {
    fn eq(&self, other: &TableName) -> bool {
        self == other.0
    }
}

impl PartialEq<String> for TableName {
    fn eq(&self, other: &String) -> bool {
        self.0 == other.as_str()
    }
}

impl PartialEq<&String> for TableName {
    fn eq(&self, other: &&String) -> bool {
        self.0 == other.as_str()
    }
}

impl PartialEq<TableName> for String {
    fn eq(&self, other: &TableName) -> bool {
        self.as_str() == other.0
    }
}

impl serde::Serialize for TableName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}
