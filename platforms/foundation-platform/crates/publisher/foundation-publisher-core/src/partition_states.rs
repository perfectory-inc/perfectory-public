//! The 시도 states a Gold table of appended row versions that commits a 시도 at a time records on
//! every commit. One part for the table's writer (the publisher's kind driver) and what follows it
//! (its current table, the publication of a rebuild), so they read one property one way.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Context;
use lakehouse_infrastructure::IcebergSnapshotSummary;

/// The table's commit number.
pub const VERSION_SEQ_PROPERTY: &str = "foundation.version-seq";

/// Each 시도's state after the commit, on every commit of a table that commits
/// a 시도 at a time.
///
/// The newest commit alone says what every 시도 was built from, so a 시도 no run touched for longer
/// than the snapshots are kept still has its base.
pub const PARTITION_STATE_PROPERTY: &str = "foundation.partition-state";

/// What a build of a 시도 read: its input pins, the code and the served parcel edition.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BuiltFrom {
    pub pins: BTreeMap<String, i64>,
    pub code_version: String,
    pub served_edition: String,
}

/// One 시도 at the head: the version it was built at and its current rows.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SidoState {
    pub version: String,
    pub current_records: u64,
    /// The version of the build that last changed a row of the 시도; absent when that is `version`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows_version: Option<String>,
}

impl SidoState {
    /// What moves only when a row of the 시도 does, whatever its `version` does: the input version of a reader that
    /// follows one 시도's content.
    #[must_use]
    pub fn rows_version(&self) -> &str {
        self.rows_version.as_deref().unwrap_or(&self.version)
    }
}

/// [`PARTITION_STATE_PROPERTY`]: every 시도's state, and what each version they name was built from
/// (kept once: after a whole run every 시도 names one version).
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PartitionStates {
    pub versions: BTreeMap<String, BuiltFrom>,
    pub sidos: BTreeMap<String, SidoState>,
    /// The 시도 the run that recorded these states set out to build: every 시도 of its inputs and
    /// of the table's head. A run that stopped part way leaves some of them unrecorded; states
    /// written before this was kept name none.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub owed: BTreeSet<String>,
}

impl PartitionStates {
    /// The states the base commit of `history` (`main`'s lineage, newest first) records; none for a
    /// table with no commit, or one whose commits were all of the whole table.
    ///
    /// # Errors
    /// Returns an error when the property is not the states' JSON.
    pub fn of(history: &[IcebergSnapshotSummary]) -> anyhow::Result<Self> {
        history
            .iter()
            .find(|snapshot| snapshot.summary.contains_key(VERSION_SEQ_PROPERTY))
            .and_then(|snapshot| snapshot.summary.get(PARTITION_STATE_PROPERTY))
            .map_or_else(
                || Ok(Self::default()),
                |text| {
                    serde_json::from_str(text).with_context(|| {
                        format!("{PARTITION_STATE_PROPERTY} is not the 시도 states")
                    })
                },
            )
    }

    /// What `sido` was built from, when the head records it.
    #[must_use]
    pub fn built_from(&self, sido: &str) -> Option<&BuiltFrom> {
        self.sidos
            .get(sido)
            .and_then(|state| self.versions.get(&state.version))
    }

    /// Records that `sido` now stands at `version`, built from `from`, with `current_records`
    /// current rows, any of which the build `changed` or none; a version no 시도 names any more is
    /// dropped.
    pub fn record(
        &mut self,
        sido: &str,
        version: &str,
        from: &BuiltFrom,
        current_records: u64,
        changed: bool,
    ) {
        let rows_version = self
            .sidos
            .get(sido)
            .filter(|_| !changed)
            .map(|state| state.rows_version().to_owned())
            .filter(|kept| kept != version);
        self.sidos.insert(
            sido.to_owned(),
            SidoState {
                version: version.to_owned(),
                current_records,
                rows_version,
            },
        );
        self.versions.insert(version.to_owned(), from.clone());
        let named: BTreeSet<&String> = self.sidos.values().map(|state| &state.version).collect();
        self.versions.retain(|version, _| named.contains(version));
    }

    /// Whether every 시도 the states owe is among them, and every one was built at one code version
    /// from one served parcel edition: a head a reader of the whole table may pin. A run that
    /// commits a 시도 at a time leaves, between its first and its last 시도, a head where some 시도
    /// stand at the new code or edition and the rest at the old one, or, in a table built anew, not
    /// at all; a 시도's input pins may differ, which is what a run of one 시도 leaves.
    #[must_use]
    pub fn settled(&self) -> bool {
        if !self.missing().is_empty() {
            return false;
        }
        let mut built = self.sidos.values().map(|state| {
            self.versions
                .get(&state.version)
                .map(|from| (from.code_version.as_str(), from.served_edition.as_str()))
        });
        let Some(first) = built.next() else {
            return true;
        };
        first.is_some() && built.all(|each| each == first)
    }

    /// The 시도 the last run set out to build ([`Self::owed`]) that no run has built yet.
    #[must_use]
    pub fn missing(&self) -> Vec<&str> {
        self.owed
            .iter()
            .map(String::as_str)
            .filter(|sido| !self.sidos.contains_key(*sido))
            .collect()
    }

    /// The property's text.
    ///
    /// # Errors
    /// Returns an error when the states cannot be written as JSON.
    pub fn property(&self) -> anyhow::Result<String> {
        Ok(serde_json::to_string(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn states(sidos: &[(&str, &str, &str)]) -> PartitionStates {
        let mut states = PartitionStates::default();
        for (sido, code, edition) in sidos {
            let from = BuiltFrom {
                pins: BTreeMap::new(),
                code_version: (*code).to_owned(),
                served_edition: (*edition).to_owned(),
            };
            states.record(sido, &format!("{code}-{edition}-{sido}"), &from, 1, true);
        }
        states
    }

    #[test]
    fn a_head_is_settled_when_every_sido_has_one_code_and_edition() {
        assert!(PartitionStates::default().settled());
        assert!(states(&[("11", "c1", "e1"), ("26", "c1", "e1")]).settled());
        assert!(!states(&[("11", "c2", "e1"), ("26", "c1", "e1")]).settled());
        assert!(!states(&[("11", "c1", "e2"), ("26", "c1", "e1")]).settled());
        // A table built anew holds the 시도 built so far, all at one code.
        let mut first = states(&[("36", "c1", "e1")]);
        first.owed = ["11", "36"].map(str::to_owned).into();
        assert_eq!(first.missing(), ["11"]);
        assert!(!first.settled());
        first.owed.remove("11");
        assert!(first.settled());
    }

    /// Builds that find a 시도's rows the same leave its rows' version where it was, however many they are, and the one
    /// that changes a row moves it.
    #[test]
    fn a_sido_s_rows_version_moves_with_its_rows_alone() -> anyhow::Result<()> {
        let from = BuiltFrom {
            pins: BTreeMap::new(),
            code_version: "c".to_owned(),
            served_edition: "e".to_owned(),
        };
        let mut states = PartitionStates::default();
        let mut found = Vec::new();
        for (version, changed) in [
            ("v1", true),
            ("v2", false),
            ("v3", false),
            ("v4", true),
            ("v5", false),
            ("v4", false),
        ] {
            states.record("99", version, &from, 1, changed);
            states = serde_json::from_str(&states.property()?)?;
            found.push(states.sidos["99"].rows_version().to_owned());
        }
        assert_eq!(found, ["v1", "v1", "v1", "v4", "v4", "v4"]);
        // A 시도 the states did not know is at the version that recorded it.
        states.record("98", "v9", &from, 1, false);
        assert_eq!(states.sidos["98"].rows_version(), "v9");
        // What an earlier commit kept beside them is passed over.
        let earlier: SidoState =
            serde_json::from_str(r#"{"version":"v1","current_records":3,"digest_sum":"12"}"#)?;
        assert_eq!(earlier.rows_version(), "v1");
        Ok(())
    }
}
