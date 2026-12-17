//! A snapshot read by id, and what keeps it from expiring (root ADR-0338, SSOT program item 11).
//!
//! Snapshot expiry keeps 30 days of `main` and every tagged snapshot. A reader that reads a snapshot by
//! id says, in the type it hands the read, what keeps that snapshot: the head its own run resolved a
//! moment before, a reader tag the lakehouse maintenance contract declares, or nothing (and what
//! happens when it is gone). The readers are the callers of the reads that take a [`SnapshotPin`];
//! no list of them is kept anywhere else.

use std::fmt;

/// The lakehouse maintenance contract: its `snapshot_expiry.reader_pins.tags` are the reader tags
/// (and its `current_table_first_fill`, `current_first_fill`).
pub(crate) const MAINTENANCE_CONTRACT: &str =
    include_str!("../../../../infra/lakehouse/contracts/lakehouse-maintenance.contract.json");

/// A reader tag the lakehouse maintenance contract declares (`snapshot_expiry.reader_pins.tags`).
///
/// Made only by [`reader_tag!`](crate::reader_tag), which checks the name against the contract
/// while compiling: a tag the contract does not declare does not compile.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ReaderTag(&'static str);

impl ReaderTag {
    /// The contract's tag of that name; fails const evaluation for a name it does not declare.
    /// Called through [`reader_tag!`](crate::reader_tag), which evaluates it in a constant.
    ///
    /// # Panics
    /// At compile time (in the constant [`reader_tag!`](crate::reader_tag) writes) when the contract
    /// declares no reader tag of this name.
    #[doc(hidden)]
    #[must_use]
    pub const fn declared(name: &'static str) -> Self {
        assert!(
            contract_declares_tag(MAINTENANCE_CONTRACT.as_bytes(), name.as_bytes()),
            "not a reader tag lakehouse-maintenance.contract.json snapshot_expiry.reader_pins.tags declares"
        );
        Self(name)
    }

    /// The tag's name as the contract writes it (a prefix ends in `-`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

/// The reader tag of that name, checked against the lakehouse maintenance contract while compiling.
#[macro_export]
macro_rules! reader_tag {
    ($name:literal) => {{
        const TAG: $crate::ReaderTag = $crate::ReaderTag::declared($name);
        TAG
    }};
}

/// What keeps a snapshot a reader reads by id.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeptBy {
    /// The table's head, resolved by the same run a moment before: well inside the 30-day window.
    Head,
    /// A reader tag the reader's lane makes before it reads (and releases by its own rule).
    Tag(ReaderTag),
    /// Nothing keeps it: what the reader does when the snapshot has expired.
    Unkept(&'static str),
}

/// A snapshot to read by id, with what keeps it. The reads that take one are the only way a
/// snapshot is read by id (`duckdb_parquet_stage::table_at`, `IcebergRestCatalog::load_snapshot_manifest_list`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SnapshotPin {
    id: i64,
    kept_by: KeptBy,
}

impl SnapshotPin {
    /// `id`, the head the same run resolved a moment before.
    #[must_use]
    pub const fn head(id: i64) -> Self {
        Self {
            id,
            kept_by: KeptBy::Head,
        }
    }

    /// `id`, kept by the reader tag `tag` (made with [`reader_tag!`](crate::reader_tag)).
    #[must_use]
    pub const fn tagged(id: i64, tag: ReaderTag) -> Self {
        Self {
            id,
            kept_by: KeptBy::Tag(tag),
        }
    }

    /// `id`, kept by nothing; `on_expiry` says what the reader does once it is gone.
    #[must_use]
    pub const fn unkept(id: i64, on_expiry: &'static str) -> Self {
        Self {
            id,
            kept_by: KeptBy::Unkept(on_expiry),
        }
    }

    /// The snapshot id.
    #[must_use]
    pub const fn id(self) -> i64 {
        self.id
    }

    /// What keeps it.
    #[must_use]
    pub const fn kept_by(self) -> KeptBy {
        self.kept_by
    }
}

impl fmt::Display for SnapshotPin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kept_by {
            KeptBy::Head => write!(formatter, "snapshot {} (the run's head)", self.id),
            KeptBy::Tag(tag) => write!(formatter, "snapshot {} (kept by tag {})", self.id, tag.0),
            KeptBy::Unkept(on_expiry) => write!(
                formatter,
                "snapshot {} (kept by nothing: {on_expiry})",
                self.id
            ),
        }
    }
}

/// Whether `contract`'s `snapshot_expiry.reader_pins.tags` object has the key `name`, read while
/// compiling: the first `"tags"` key after `"reader_pins"`, then its object's keys at its own depth.
const fn contract_declares_tag(contract: &[u8], name: &[u8]) -> bool {
    let Some(pins) = find(contract, b"\"reader_pins\"", 0) else {
        return false;
    };
    let Some(tags) = find(contract, b"\"tags\"", pins) else {
        return false;
    };
    let Some(mut at) = find(contract, b"{", tags) else {
        return false;
    };
    at += 1;
    let mut depth = 1usize;
    let mut expect_key = true;
    while at < contract.len() && depth > 0 {
        match contract[at] {
            b'"' => {
                let start = at + 1;
                let end = string_end(contract, start);
                if depth == 1 && expect_key && same(contract, start, end, name) {
                    return true;
                }
                expect_key = false;
                at = end + 1;
                continue;
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b',' if depth == 1 => expect_key = true,
            _ => {}
        }
        at += 1;
    }
    false
}

/// The index of the closing quote of the JSON string whose text starts at `at`.
const fn string_end(text: &[u8], mut at: usize) -> usize {
    while at < text.len() && text[at] != b'"' {
        at += if text[at] == b'\\' { 2 } else { 1 };
    }
    at
}

const fn same(text: &[u8], start: usize, end: usize, name: &[u8]) -> bool {
    if end - start != name.len() {
        return false;
    }
    let mut index = 0;
    while index < name.len() {
        if text[start + index] != name[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// The index just past the first `needle` at or after `from`.
const fn find(text: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let mut at = from;
    while at + needle.len() <= text.len() {
        if same(text, at, at + needle.len(), needle) {
            return Some(at + needle.len());
        }
        at += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_one_the_contract_declares() {
        let contract = MAINTENANCE_CONTRACT.as_bytes();
        for tag in [
            "served-",
            "baking-",
            "foundation-gold-input-",
            "foundation-gold-build",
        ] {
            assert!(contract_declares_tag(contract, tag.as_bytes()), "{tag}");
        }
        // A key of a tag's own object, and a word the reason mentions, are not tags.
        for not_a_tag in ["prefix", "made_by", "readers", "head"] {
            assert!(
                !contract_declares_tag(contract, not_a_tag.as_bytes()),
                "{not_a_tag}"
            );
        }
        assert_eq!(reader_tag!("baking-").as_str(), "baking-");
    }
}
