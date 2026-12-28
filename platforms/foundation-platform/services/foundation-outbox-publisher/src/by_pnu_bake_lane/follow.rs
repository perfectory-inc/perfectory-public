//! The gate of a lane whose rows another lane's documents place: the unit
//! price lane serves a unit under the PNU the building lane's document carries it, so it bakes a Gold
//! snapshot only once the building lane serves a building Gold built from the same snapshots of the
//! inputs that place a unit (the rebuild contract's `pins_from`). Both pins are the ones each AWS
//! commit records; the host's `lane_follow_gate.py` read the same from the Spark Golds.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use foundation_publisher_by_pnu::by_pnu_serving_pins::pins_at;
use foundation_publisher_core::{
    by_pnu_gateway_contract::ByPnuLane, partition_states::PartitionStates,
};
use lakehouse_domain::GOLD_PLACE_ID_REGISTRY;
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

/// The last commit of the place registry's lineage `releases` (newest first) that changed a place.
///
/// A compaction changes none, nor a release that found every place as it was. It is the one a Gold
/// and a copy of the data API pin, so every door names an edition by the same release.
///
/// # Errors
/// The registry holds no release.
pub(super) fn last_release(releases: &[IcebergSnapshotSummary]) -> anyhow::Result<i64> {
    lakehouse_infrastructure::data_head(releases)
        .map(|release| release.snapshot_id)
        .with_context(|| format!("{} holds no release", GOLD_PLACE_ID_REGISTRY.table_name))
}

/// Why a Gold whose commit pinned `mine` is built from older places than those served: `None` when it
/// is not.
///
/// `releases` is the place registry's lineage, newest first. The Gold is held to its last release
/// ([`last_release`]), not to the head.
///
/// # Errors
/// The registry holds no release.
pub(super) fn older_places(
    releases: &[IcebergSnapshotSummary],
    mine: &BTreeMap<String, i64>,
) -> anyhow::Result<Option<String>> {
    let table = GOLD_PLACE_ID_REGISTRY.table_name;
    let served = last_release(releases)?;
    let Some(pinned) = mine.get(table.as_str()).copied() else {
        return Ok(Some(format!("was built before it read {table}")));
    };
    let built_from_it = releases
        .iter()
        .take_while(|commit| commit.snapshot_id != served)
        .any(|commit| commit.snapshot_id == pinned)
        || pinned == served;
    Ok((!built_from_it).then(|| {
        format!("was built from the places of {table} {pinned}, before the release {served}")
    }))
}

/// Why the rows a Gold holds at its snapshot `at` are not all built from the last place release: `None` when they are.
///
/// `history` is the Gold's lineage, newest first, `main`'s or the past of `at`. One that commits a 시도 at a time holds
/// each as the last build of it left it, so every 시도 is asked ([`older_places`]), and not its last commit alone.
///
/// # Errors
/// The registry holds no release, or the lineage does not hold `at` or says nothing of what a 시도 was built from.
pub(super) fn older_rows(
    releases: &[IcebergSnapshotSummary],
    history: &[IcebergSnapshotSummary],
    at: i64,
) -> anyhow::Result<Option<String>> {
    let from = history
        .iter()
        .position(|commit| commit.snapshot_id == at)
        .with_context(|| format!("the table no longer holds snapshot {at}"))?;
    let states = PartitionStates::of(&history[from..])?;
    if states.sidos.is_empty() {
        return older_places(releases, &pins_at(history, at)?);
    }
    if let Some(sido) = states.missing().first() {
        return Ok(Some(format!("holds no 시도 {sido} yet")));
    }
    older_sidos(releases, &states, at)
}

/// [`older_rows`] of a Gold whose 시도 are committed one at a time, `states` at its snapshot `at`: of those that are
/// built, whatever others it still owes.
pub(super) fn older_sidos(
    releases: &[IcebergSnapshotSummary],
    states: &PartitionStates,
    at: i64,
) -> anyhow::Result<Option<String>> {
    for sido in states.sidos.keys() {
        let built = states
            .built_from(sido)
            .with_context(|| format!("snapshot {at} says not what 시도 {sido} was built from"))?;
        if let Some(why) = older_places(releases, &built.pins)? {
            return Ok(Some(format!("{why} (시도 {sido})")));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use foundation_publisher_core::partition_states::{
        BuiltFrom, PARTITION_STATE_PROPERTY, VERSION_SEQ_PROPERTY,
    };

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

    /// The unit price lane follows the building lane by the two registers.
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

    /// A Gold built from the served release bakes, also when the registry was compacted after it or
    /// released again with every place as it was; one built from an earlier release, or before Golds
    /// read the places, waits.
    #[test]
    fn a_gold_of_an_older_place_release_waits() -> anyhow::Result<()> {
        let of = |snapshot_id: i64, operation: &str, added: Option<&str>| {
            let mut commit = commit(snapshot_id, &[]);
            commit.summary.extend(
                [
                    ("operation", operation),
                    ("total-records", "2"),
                    ("total-data-files", "2"),
                    ("total-delete-files", "0"),
                ]
                .into_iter()
                .chain(added.map(|rows| ("added-records", rows)))
                .map(|(key, value)| (key.to_owned(), value.to_owned())),
            );
            commit
        };
        let releases = [
            of(9, "replace", Some("2")),
            of(8, "append", None),
            of(7, "append", Some("1")),
            of(5, "replace", Some("1")),
            of(3, "append", Some("1")),
        ];
        let built_from = |snapshot: i64| {
            older_places(
                &releases,
                &BTreeMap::from([(GOLD_PLACE_ID_REGISTRY.table_name.to_string(), snapshot)]),
            )
        };
        for same in [9, 8, 7] {
            assert_eq!(built_from(same)?, None, "{same}");
        }
        for older in [5, 3, 1] {
            let why = built_from(older)?.unwrap_or_default();
            assert!(why.contains("before the release 7"), "{older}: {why}");
        }
        let why = older_places(&releases, &BTreeMap::new())?.unwrap_or_default();
        assert!(why.contains("before it read"), "{why}");
        Ok(())
    }

    /// A Gold that commits a 시도 at a time is of a release once every 시도 is, whatever its last commit read.
    #[test]
    fn a_gold_is_of_a_release_once_every_sido_is() -> anyhow::Result<()> {
        let registry = GOLD_PLACE_ID_REGISTRY.table_name.as_str();
        let releases = [commit(7, &[]), commit(5, &[])];
        let built = |sidos: &[(&str, i64)], owed: &[&str]| -> anyhow::Result<_> {
            let mut states = PartitionStates {
                owed: owed.iter().map(|sido| (*sido).to_owned()).collect(),
                ..PartitionStates::default()
            };
            for (sido, release) in sidos {
                let from = BuiltFrom {
                    pins: BTreeMap::from([(registry.to_owned(), *release)]),
                    code_version: "code".to_owned(),
                    served_edition: "edition".to_owned(),
                    editions: BTreeMap::new(),
                };
                states.record(sido, &format!("v{release}"), &from, 1, None);
            }
            let mut last = commit(70, &[(registry, 7)]);
            last.summary.extend([
                (VERSION_SEQ_PROPERTY.to_owned(), "2".to_owned()),
                (PARTITION_STATE_PROPERTY.to_owned(), states.property()?),
            ]);
            older_rows(&releases, &[last], 70)
        };
        assert_eq!(built(&[("98", 7), ("99", 7)], &["98", "99"])?, None);
        let behind = built(&[("98", 5), ("99", 7)], &["98", "99"])?.unwrap_or_default();
        assert!(
            behind.contains("before the release 7 (시도 98)"),
            "{behind}"
        );
        let missing = built(&[("99", 7)], &["98", "99"])?.unwrap_or_default();
        assert!(missing.contains("no 시도 98"), "{missing}");
        // A table committed whole says it by its last commit's pins.
        let whole = |release| older_rows(&releases, &[commit(70, &[(registry, release)])], 70);
        assert_eq!(whole(7)?, None);
        assert!(whole(5)?.is_some());
        assert!(older_rows(&releases, &[commit(70, &[(registry, 7)])], 71).is_err());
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
