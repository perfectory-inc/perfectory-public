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

    /// A smoke copy's name (root ADR-0626 rule 7): `namespace.table_smoke`, the one kind of table no contract
    /// declares, created and written only by the dev rig's checks. Anything else is refused.
    #[must_use]
    pub fn smoke(name: &str) -> Option<Self> {
        let (namespace, table) = name.split_once('.')?;
        let valid = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        };
        (valid(namespace) && valid(table) && table.ends_with("_smoke"))
            .then(|| Self(Box::leak(name.to_owned().into_boxed_str())))
    }

    /// A name as the catalog spells it: a contract's table ([`Self::known`]) or a smoke copy ([`Self::smoke`]).
    #[must_use]
    pub fn declared(name: &str) -> Option<Self> {
        Self::known(name).or_else(|| Self::smoke(name))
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
// names-are-declared-once: the dev rig's synthetic smoke table, which no contract declares (above).
pub const CATALOG_WRITES_CHECK_SMOKE: TableName =
    TableName::new("silver.catalog_writes_check_smoke");

impl From<TableName> for String {
    fn from(name: TableName) -> Self {
        name.0.to_owned()
    }
}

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
