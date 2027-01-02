//! What the public may not see now: one private file, which the closing lane alone writes
//! (`config/r2-connections.contract.json` `public_closing`).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context as _};
use serde::Deserialize;

#[cfg(test)]
mod tests;

/// The version of the file this reads.
const SCHEMA_VERSION: u32 = 1;

const CONTRACT: &str = include_str!("../../../config/r2-connections.contract.json");

#[derive(Deserialize)]
struct Contract {
    public_closing: Written,
}

/// How the closing lane writes the file.
#[derive(Deserialize)]
struct Written {
    object_key: String,
    schema_version: u32,
}

/// Where the closed list lies.
///
/// # Errors
///
/// The contract says no place, or the lane writes another version than this reads.
pub fn object_key() -> anyhow::Result<String> {
    let Contract { public_closing } =
        serde_json::from_str(CONTRACT).context("the contract of the closed list")?;
    ensure!(
        public_closing.schema_version == SCHEMA_VERSION,
        "the closing lane writes the list's version {}",
        public_closing.schema_version
    );
    Ok(public_closing.object_key)
}

/// The closed list.
#[derive(Debug, Deserialize)]
pub struct Closed {
    schema_version: u32,
    /// By the name of a section. A list without them closes something this service would go on showing.
    sections: BTreeMap<String, ClosedSection>,
}

/// What is closed of one section.
#[derive(Debug, Deserialize)]
struct ClosedSection {
    /// All of it.
    whole: bool,
    /// The parcels it is closed for until it is opened by name.
    places: BTreeSet<String>,
    /// The parcels where it names a closed case, with the revision that closed it.
    cases: BTreeMap<String, i64>,
}

impl Closed {
    /// The list in the file `bytes`.
    ///
    /// # Errors
    ///
    /// The file is of another shape: what it closes would go on being shown.
    pub fn read(bytes: &[u8]) -> anyhow::Result<Self> {
        let closed: Self = serde_json::from_slice(bytes)?;
        ensure!(
            closed.schema_version == SCHEMA_VERSION,
            "the closed list's shape is {}",
            closed.schema_version
        );
        Ok(closed)
    }

    /// Whether `section` of the parcel `place_id` is closed, read from files that left out every case closed up to the
    /// revision `left_out`. Older files left out fewer, so a step back to them closes again what they still name.
    #[must_use]
    pub fn holds(&self, section: &str, place_id: &str, left_out: i64) -> bool {
        self.sections.get(section).is_some_and(|closed| {
            let case = closed.cases.get(place_id);
            closed.whole
                || closed.places.contains(place_id)
                || case.is_some_and(|closed_at| *closed_at > left_out)
        })
    }
}
