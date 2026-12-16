//! A snapshot a read names by id, with what keeps it there until the read (root ADR-0338).
//!
//! Snapshot expiry keeps 30 days and the snapshots a reader tag holds. Every Rust read of one snapshot
//! (`duckdb_parquet_stage::table_at` / `rows_at`, `IcebergRestCatalog::load_snapshot_manifest_list`)
//! takes a [`PinnedSnapshot`], so what keeps it is said at the read and the compiler finds every reader
//! (SSOT item 11): no hand list of reading files to keep in step.

/// What keeps a snapshot a read names until it reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeptBy {
    /// The table's head this same run read: expiry keeps the current snapshot (`retain_last`) and
    /// everything younger than the window.
    Head,
    /// A reader tag of the maintenance contract's `snapshot_expiry.reader_pins.tags`.
    Tag(ReaderTag),
    /// Nothing: the reader refuses a snapshot expiry removed, and this says why that is safe.
    Unkept(&'static str),
}

/// The reader tags the code makes, each a key of `snapshot_expiry.reader_pins.tags`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReaderTag {
    /// `served-`: the snapshot a by-PNU served manifest reflects.
    Served,
    /// `baking-`: the snapshot a by-PNU generation bakes from.
    Baking,
    /// `foundation-gold-input-`: a Gold producer's Silver inputs at its last build.
    GoldInput,
    /// `foundation-gold-build`: the producer commit recording the Silver pins, and `main` back to it.
    GoldBuild,
}

impl ReaderTag {
    /// Every reader tag, for the check against the contract.
    pub const ALL: [Self; 4] = [Self::Served, Self::Baking, Self::GoldInput, Self::GoldBuild];

    /// The tag's key in the maintenance contract.
    #[must_use]
    pub const fn contract_key(self) -> &'static str {
        match self {
            Self::Served => "served-",
            Self::Baking => "baking-",
            Self::GoldInput => "foundation-gold-input-",
            Self::GoldBuild => "foundation-gold-build",
        }
    }
}

/// A snapshot id and what keeps it until the read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinnedSnapshot {
    /// The snapshot id.
    pub id: i64,
    /// What keeps it.
    pub kept_by: KeptBy,
}

impl PinnedSnapshot {
    /// The head this run read.
    #[must_use]
    pub const fn head(id: i64) -> Self {
        Self {
            id,
            kept_by: KeptBy::Head,
        }
    }

    /// A snapshot a reader tag holds.
    #[must_use]
    pub const fn tagged(id: i64, tag: ReaderTag) -> Self {
        Self {
            id,
            kept_by: KeptBy::Tag(tag),
        }
    }

    /// A snapshot nothing keeps; `why` says why the reader is safe when it is gone.
    #[must_use]
    pub const fn unkept(id: i64, why: &'static str) -> Self {
        Self {
            id,
            kept_by: KeptBy::Unkept(why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ReaderTag;

    #[test]
    fn the_reader_tags_are_the_contracts() -> Result<(), Box<dyn std::error::Error>> {
        let contract: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../infra/lakehouse/contracts/lakehouse-maintenance.contract.json"
            ))?)?;
        let tags = contract["snapshot_expiry"]["reader_pins"]["tags"]
            .as_object()
            .ok_or("reader_pins.tags is an object")?;
        let mut keys: Vec<&str> = tags.keys().map(String::as_str).collect();
        let mut ours: Vec<&str> = ReaderTag::ALL
            .iter()
            .map(|tag| tag.contract_key())
            .collect();
        keys.sort_unstable();
        ours.sort_unstable();
        assert_eq!(keys, ours);
        Ok(())
    }
}
