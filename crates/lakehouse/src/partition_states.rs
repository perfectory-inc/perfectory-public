//! The 시도 states a Gold table of appended row versions that commits a 시도 at a time records on
//! every commit, and the head a reader of the whole table may pin (decision
//! 2-7). One part for the table's writer (the publisher's kind driver) and its readers (the by-PNU
//! bake), so the two read one property one way.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Context;
use chrono::NaiveDate;
use lakehouse_infrastructure::{IcebergRestCatalog, IcebergSnapshotSummary};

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
    /// The day of the edition each input held at its pin, where its loads record one
    /// (`source_editions`), or the day a table that follows a list was last collected.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub editions: BTreeMap<String, NaiveDate>,
}

/// One 시도 at the head: the version it was built at and its current rows.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SidoState {
    pub version: String,
    pub current_records: u64,
    /// The 시도's own fingerprint: the digest sum of its current rows (the table fingerprint's
    /// sum, of this 시도 alone), as text. It moves only when a row of the 시도 changes, whatever its
    /// `version` does: what a reader that follows one 시도's content takes as its input version.
    /// Absent for a 시도 whose rows were appended before the table kept it (a whole-table commit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest_sum: Option<String>,
}

impl SidoState {
    /// [`Self::digest_sum`] as a number.
    ///
    /// # Errors
    /// Returns an error when the recorded sum is not a number.
    pub fn digest_sum(&self) -> anyhow::Result<Option<u128>> {
        self.digest_sum
            .as_deref()
            .map(|text| {
                text.parse()
                    .with_context(|| format!("the 시도 digest sum {text:?} is not a number"))
            })
            .transpose()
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
    /// Whether every 시도 the recording run set out to build stands at `version`, so a run at
    /// `version` has nothing to do without reading its inputs. Not when the states name no 시도
    /// owed: what a run that died left behind is found only by reading the inputs.
    #[must_use]
    pub fn finished_at(&self, version: &str) -> bool {
        !self.owed.is_empty()
            && self.owed.iter().all(|sido| {
                self.sidos
                    .get(sido)
                    .is_some_and(|state| state.version == version)
            })
    }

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
    /// current rows whose digests sum to `digest_sum` (when known); a version no 시도 names any
    /// more is dropped.
    pub fn record(
        &mut self,
        sido: &str,
        version: &str,
        from: &BuiltFrom,
        current_records: u64,
        digest_sum: Option<u128>,
    ) {
        self.sidos.insert(
            sido.to_owned(),
            SidoState {
                version: version.to_owned(),
                current_records,
                digest_sum: digest_sum.map(|sum| sum.to_string()),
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

    /// The day the whole table reflects each `silver` dataset it was built from through: the oldest
    /// edition over the 시도, `None` when one of them was built from an edition nobody recorded.
    ///
    /// A 시도 none of whose rows changed is recorded at its new inputs as any other, so it holds no
    /// dataset at an old day.
    #[must_use]
    pub fn reflected_editions(&self) -> BTreeMap<String, Option<NaiveDate>> {
        let inputs: BTreeSet<&String> = self
            .versions
            .values()
            .flat_map(|from| from.pins.keys())
            .collect();
        inputs
            .into_iter()
            .filter_map(|input| {
                let dataset = input.strip_prefix("silver.")?;
                let days: Option<Vec<NaiveDate>> = self
                    .versions
                    .values()
                    .map(|from| from.editions.get(input).copied())
                    .collect();
                Some((
                    dataset.to_owned(),
                    days.and_then(|days| days.into_iter().min()),
                ))
            })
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

/// The newest snapshot of `history` (`main`'s lineage, newest first) a reader of the whole table
/// may pin: one whose newest commit of the table records no 시도 states
/// (a commit of the whole table) or states that are [settled](PartitionStates::settled). The
/// snapshots after a commit that is not settled are skipped with it: they hold its rows. `None` when
/// the history holds none: no snapshot, or every one a run left part way.
///
/// A compaction is never the one pinned (`lakehouse_infrastructure::data_head`): it changes no row,
/// so pinning it would move the reader's pin and rebuild what it built.
///
/// # Errors
/// Returns an error when a commit's states are not the states' JSON.
pub fn settled_snapshot(history: &[IcebergSnapshotSummary]) -> anyhow::Result<Option<i64>> {
    if history.iter().all(|snapshot| !snapshot.changes_rows()) {
        return Ok(
            lakehouse_infrastructure::data_head(history).map(|snapshot| snapshot.snapshot_id)
        );
    }
    let mut candidate = None;
    for snapshot in history.iter().filter(|snapshot| snapshot.changes_rows()) {
        let first = *candidate.get_or_insert(snapshot.snapshot_id);
        if !snapshot.summary.contains_key(VERSION_SEQ_PROPERTY) {
            continue;
        }
        let settled = match snapshot.summary.get(PARTITION_STATE_PROPERTY) {
            None => true,
            Some(text) => serde_json::from_str::<PartitionStates>(text)
                .with_context(|| format!("{PARTITION_STATE_PROPERTY} is not the 시도 states"))?
                .settled(),
        };
        if settled {
            return Ok(Some(first));
        }
        candidate = None;
    }
    Ok(candidate)
}

/// [`settled_snapshot`] of `table` as the catalog holds it: `None` for a missing table or one with
/// no snapshot.
///
/// # Errors
/// Returns an error when the catalog cannot be read, a commit's states are not their JSON, a rebuild
/// of the table is not published ([`IcebergRestCatalog::load_input_pin`]), or the table has snapshots
/// and none of them is settled: a reader then waits for the run that commits the rest, rather than
/// pin a head of two code versions or editions.
pub async fn settled_head(
    catalog: &IcebergRestCatalog,
    table: lakehouse_domain::TableName,
) -> anyhow::Result<Option<i64>> {
    catalog.load_input_pin(table).await?;
    let history = catalog
        .load_main_snapshot_history(table)
        .await
        .with_context(|| format!("failed to read the {table} snapshot history"))?
        .unwrap_or_default();
    let settled = settled_snapshot(&history)?;
    anyhow::ensure!(
        settled.is_some() || history.is_empty(),
        "no snapshot {table} holds has every 시도 at one code version and served parcel edition: \
        a run committed some 시도 and the rest wait for the next"
    );
    Ok(settled)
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
                editions: BTreeMap::new(),
            };
            states.record(sido, &format!("{code}-{edition}-{sido}"), &from, 1, None);
        }
        states
    }

    #[test]
    fn a_sido_with_no_changed_row_advances_with_the_edition_it_was_built_from() {
        let from = |snapshot: i64, day: Option<NaiveDate>| BuiltFrom {
            pins: BTreeMap::from([("silver.land_use_plan".to_owned(), snapshot)]),
            code_version: "code".to_owned(),
            served_edition: String::new(),
            editions: day
                .map(|day| ("silver.land_use_plan".to_owned(), day))
                .into_iter()
                .collect(),
        };
        let through = |states: &PartitionStates| states.reflected_editions()["land_use_plan"];
        let november = NaiveDate::from_ymd_opt(2026, 11, 9);
        let december = NaiveDate::from_ymd_opt(2026, 12, 9);
        let mut states = PartitionStates::default();
        states.record("36", "november", &from(1, november), 3, Some(7));
        states.record("28", "november", &from(1, november), 5, Some(8));
        states.record("36", "december", &from(2, december), 4, Some(9));
        assert_eq!(through(&states), november, "28 is not built from it yet");
        // The same rows and digest: the new edition changed nothing of the 시도.
        states.record("28", "december", &from(2, december), 5, Some(8));
        assert_eq!(through(&states), december);
        states.record("28", "unrecorded", &from(3, None), 5, Some(8));
        assert_eq!(through(&states), None);
    }

    fn commit(id: i64, states: Option<&PartitionStates>) -> anyhow::Result<IcebergSnapshotSummary> {
        let mut summary = BTreeMap::from([(VERSION_SEQ_PROPERTY.to_owned(), id.to_string())]);
        if let Some(states) = states {
            summary.insert(PARTITION_STATE_PROPERTY.to_owned(), states.property()?);
        }
        Ok(IcebergSnapshotSummary {
            snapshot_id: id,
            timestamp_ms: None,
            summary,
        })
    }

    fn other(id: i64) -> IcebergSnapshotSummary {
        IcebergSnapshotSummary {
            snapshot_id: id,
            timestamp_ms: None,
            summary: BTreeMap::new(),
        }
    }

    fn compaction(id: i64) -> IcebergSnapshotSummary {
        IcebergSnapshotSummary {
            snapshot_id: id,
            timestamp_ms: None,
            summary: BTreeMap::from([(
                "operation".to_owned(),
                lakehouse_infrastructure::COMPACTION_OPERATION.to_owned(),
            )]),
        }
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

    #[test]
    fn a_reader_pins_the_newest_settled_snapshot_and_what_follows_it() -> anyhow::Result<()> {
        let whole = states(&[("11", "c1", "e1"), ("26", "c1", "e1")]);
        let part = states(&[("11", "c2", "e1"), ("26", "c1", "e1")]);
        // Newest first: a maintenance snapshot over a run's first 시도, over a settled commit.
        let history = vec![
            other(5),
            commit(4, Some(&part))?,
            other(3),
            commit(2, Some(&whole))?,
        ];
        assert_eq!(settled_snapshot(&history)?, Some(3));
        // A maintenance snapshot over a settled commit is pinned itself.
        let history = vec![other(6), commit(2, Some(&whole))?];
        assert_eq!(settled_snapshot(&history)?, Some(6));
        // A whole-table commit, and history from before the table's first versions commit.
        assert_eq!(settled_snapshot(&[commit(7, None)?])?, Some(7));
        assert_eq!(settled_snapshot(&[other(8), other(1)])?, Some(8));
        // A compaction changes no row: the commit under it stays pinned, so the reader rebuilds
        // nothing; with only compactions held, the oldest of them.
        let history = vec![compaction(7), compaction(6), commit(2, Some(&whole))?];
        assert_eq!(settled_snapshot(&history)?, Some(2));
        assert_eq!(settled_snapshot(&[compaction(8), compaction(1)])?, Some(1));
        // Nothing settled, nothing at all.
        assert_eq!(settled_snapshot(&[commit(4, Some(&part))?])?, None);
        assert_eq!(settled_snapshot(&[])?, None);
        let broken = IcebergSnapshotSummary {
            summary: BTreeMap::from([
                (VERSION_SEQ_PROPERTY.to_owned(), "1".to_owned()),
                (PARTITION_STATE_PROPERTY.to_owned(), "[]".to_owned()),
            ]),
            ..other(9)
        };
        assert!(settled_snapshot(&[broken]).is_err());
        Ok(())
    }
}
