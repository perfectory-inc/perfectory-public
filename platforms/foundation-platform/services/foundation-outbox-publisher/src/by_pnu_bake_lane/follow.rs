//! The gate of a lane whose rows another lane's documents place (root ADR-0190, ADR-0333): the unit
//! price lane serves a unit under the PNU the building lane's document carries it, so it bakes a Gold
//! snapshot only once the building lane serves a building Gold built from the same snapshots of the
//! inputs that place a unit (the rebuild contract's `pins_from`). Both pins are the ones each AWS
//! commit records; the host's `lane_follow_gate.py` read the same from the Spark Golds.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use foundation_publisher_core::by_pnu_gateway_contract::ByPnuLane;
use lakehouse_infrastructure::IcebergSnapshotSummary;
use serde_json::Value;

use crate::gold_versions_support::REBUILD_CONTRACT;

/// The lane a lane's documents follow, and the inputs both Golds must have read at one snapshot.
#[derive(Debug)]
pub(super) struct Follows {
    pub(super) lane: ByPnuLane,
    pub(super) inputs: Vec<String>,
}

/// The lakehouse key pair the followed lane's served state is read with: the run's reader, given to
/// that read-only step as the store's keys. The lane's writer is scoped to its own serving folders,
/// and its reader to its read prefixes, which name the followed lane's by-pnu folder
/// (config/aws-platform.contract.json). Nothing when the run has no reader (a host or a local run):
/// the step then reads with the keys the run has.
///
/// # Errors
/// A reader that lacks a part the writer has (a session token, a credential process): the step
/// would mix the two pairs.
pub(super) fn reader_as_store_keys() -> anyhow::Result<Vec<(String, std::ffi::OsString)>> {
    const PAIRS: [(&str, &str); 4] = [
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_ACCESS_KEY_ID,
            foundation_shared_kernel::settings::names::LAKEHOUSE_READER_ACCESS_KEY_ID,
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SECRET_ACCESS_KEY,
            foundation_shared_kernel::settings::names::LAKEHOUSE_READER_SECRET_ACCESS_KEY,
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SESSION_TOKEN,
            foundation_shared_kernel::settings::names::LAKEHOUSE_READER_SESSION_TOKEN,
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_CREDENTIAL_PROCESS,
            foundation_shared_kernel::settings::names::LAKEHOUSE_READER_CREDENTIAL_PROCESS,
        ),
    ];
    if std::env::var_os(PAIRS[0].1).is_none() {
        return Ok(Vec::new());
    }
    let mut keys = Vec::new();
    for (writer, reader) in PAIRS {
        match std::env::var_os(reader) {
            Some(value) => keys.push((writer.to_owned(), value)),
            None => ensure!(
                std::env::var_os(writer).is_none(),
                "the run's reader has no {reader} but its writer has {writer}: the followed lane's \
                 state would be read with a mixed key pair"
            ),
        }
    }
    Ok(keys)
}

/// What `lane` follows: the lane baking the Gold its own Gold's `pins_from` names; `None` for a lane
/// whose Gold pins nothing to another's.
///
/// # Errors
/// A `pins_from` that is not well formed, or names a Gold no lane bakes.
pub(super) fn follows(lane: ByPnuLane) -> anyhow::Result<Option<Follows>> {
    let Some(replaced) = lakehouse_domain::replaced_of(lane.gold().table_name.as_str()) else {
        return Ok(None);
    };
    let contract: Value = serde_json::from_str(REBUILD_CONTRACT)?;
    let from = &contract["tables"][replaced]["pins_from"];
    if from.is_null() {
        return Ok(None);
    }
    let host = from["gold_table"]
        .as_str()
        .with_context(|| format!("the pins_from of {replaced} names no gold_table"))?;
    let followed = lakehouse_domain::versions_of(host)
        .with_context(|| format!("{host}, which {replaced} pins to, has no versions table"))?;
    let lane = ByPnuLane::all()?
        .into_iter()
        .find(|other| other.gold().table_name == followed)
        .with_context(|| format!("no lane bakes {followed}, which {replaced} pins to"))?;
    let inputs = from["inputs"]
        .as_array()
        .with_context(|| format!("the pins_from of {replaced} names no inputs"))?
        .iter()
        .map(|input| {
            input
                .as_str()
                .map(str::to_owned)
                .context("a pins_from input is not a table name")
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    ensure!(
        !inputs.is_empty(),
        "the pins_from of {replaced} names no inputs"
    );
    Ok(Some(Follows { lane, inputs }))
}

/// The pins the commit `snapshot` records, from `history` (`main`'s lineage, newest first): its own,
/// or for a commit that records none (a compaction) the newest one before it that does.
///
/// # Errors
/// A snapshot `main` does not hold, or no commit at or before it that records pins.
pub(super) fn pins_at(
    history: &[IcebergSnapshotSummary],
    snapshot: i64,
) -> anyhow::Result<BTreeMap<String, i64>> {
    let at = history
        .iter()
        .position(|commit| commit.snapshot_id == snapshot)
        .with_context(|| format!("main does not hold snapshot {snapshot}"))?;
    history[at..]
        .iter()
        .map(IcebergSnapshotSummary::source_snapshots)
        .find(|pins| !pins.is_empty())
        .with_context(|| format!("no commit at or before snapshot {snapshot} records its pins"))
}

/// The inputs `mine` and `theirs` read at different snapshots: none when the lane may bake.
///
/// # Errors
/// A commit that records no pin of an input: which snapshot it read cannot be told.
pub(super) fn differing(
    inputs: &[String],
    mine: &BTreeMap<String, i64>,
    theirs: &BTreeMap<String, i64>,
) -> anyhow::Result<Vec<String>> {
    let mut differ = Vec::new();
    for input in inputs {
        let (Some(own), Some(other)) = (mine.get(input), theirs.get(input)) else {
            anyhow::bail!("a commit records no pin of {input}: whether the two Golds read it alike cannot be told");
        };
        if own != other {
            differ.push(input.clone());
        }
    }
    Ok(differ)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(snapshot_id: i64, pins: &[(&str, i64)]) -> IcebergSnapshotSummary {
        let mut summary = BTreeMap::from([("operation".to_owned(), "append".to_owned())]);
        if !pins.is_empty() {
            let pins: BTreeMap<&str, String> = pins
                .iter()
                .map(|(table, id)| (*table, id.to_string()))
                .collect();
            summary.insert(
                "foundation.source-iceberg-snapshots".to_owned(),
                serde_json::to_string(&pins).unwrap_or_default(),
            );
        }
        IcebergSnapshotSummary {
            snapshot_id,
            timestamp_ms: None,
            summary,
        }
    }

    /// The unit price lane follows the building lane by the two registers (root ADR-0190).
    #[test]
    fn the_unit_price_lane_follows_the_building_lane_by_its_registers() -> anyhow::Result<()> {
        let lane = ByPnuLane::named("unit-price")?.context("the unit price lane")?;
        let found = follows(lane)?.context("the unit price lane follows a lane")?;
        assert_eq!(found.lane, ByPnuLane::Building);
        assert_eq!(
            found.inputs,
            [
                "silver.building_register_title",
                "silver.building_register_unit"
            ]
        );
        assert!(follows(ByPnuLane::Building)?.is_none());
        assert!(follows(ByPnuLane::Parcel)?.is_none());
        Ok(())
    }

    #[test]
    fn a_compaction_answers_with_the_pins_of_the_commit_before_it() -> anyhow::Result<()> {
        let history = [
            commit(9, &[]),
            commit(7, &[("silver.a", 3)]),
            commit(5, &[("silver.a", 1)]),
        ];
        assert_eq!(
            pins_at(&history, 9)?,
            BTreeMap::from([("silver.a".to_owned(), 3)])
        );
        assert_eq!(
            pins_at(&history, 5)?,
            BTreeMap::from([("silver.a".to_owned(), 1)])
        );
        assert!(pins_at(&history, 4).is_err());
        Ok(())
    }

    #[test]
    fn the_lane_waits_while_an_input_was_read_at_another_snapshot() -> anyhow::Result<()> {
        let inputs = ["silver.a".to_owned(), "silver.b".to_owned()];
        let mine = BTreeMap::from([("silver.a".to_owned(), 1), ("silver.b".to_owned(), 2)]);
        let same = mine.clone();
        let other = BTreeMap::from([("silver.a".to_owned(), 1), ("silver.b".to_owned(), 3)]);
        assert!(differing(&inputs, &mine, &same)?.is_empty());
        assert_eq!(differing(&inputs, &mine, &other)?, ["silver.b"]);
        assert!(differing(&inputs, &mine, &BTreeMap::new()).is_err());
        Ok(())
    }
}
