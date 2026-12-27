//! Which units a run rebuilds against a table's base.

use std::collections::{BTreeMap, BTreeSet};

use super::*;

const SERVED: &str = "synthetic__parcel-209906";

fn base(pins: &[(&str, i64)], code: &str, served: Option<&str>) -> Base {
    Base {
        snapshot_id: 1,
        version_seq: 1,
        pins: pins
            .iter()
            .map(|(input, snapshot)| ((*input).to_owned(), *snapshot))
            .collect(),
        currents: BTreeMap::new(),
        code_version: code.to_owned(),
        served_edition: served.map(str::to_owned),
        current_records: 0,
        fingerprint: (0, 0),
    }
}

fn pins(registry: i64, admin: i64, changes: i64) -> BTreeMap<String, i64> {
    BTreeMap::from([
        (BOUNDARY_TABLE.to_string(), 1),
        (REGISTRY_SOURCE.to_string(), registry),
        (ADMIN_SOURCE.to_string(), admin),
        (CODE_CURRENT_SOURCE.to_string(), changes),
        (LINEAGE_SOURCE.to_string(), 1),
        (LINEAGE_RUN_SOURCE.to_string(), 1),
        (HISTORY_SOURCE.to_string(), 1),
        (LEDGER_SOURCE.to_string(), 1),
    ])
}

fn at(registry: i64, admin: i64, changes: i64) -> Base {
    base(
        &[
            (BOUNDARY_TABLE.as_str(), 1),
            (REGISTRY_SOURCE.as_str(), registry),
            (ADMIN_SOURCE.as_str(), admin),
            (CODE_CURRENT_SOURCE.as_str(), changes),
            (LINEAGE_SOURCE.as_str(), 1),
            (LINEAGE_RUN_SOURCE.as_str(), 1),
            (HISTORY_SOURCE.as_str(), 1),
            (LEDGER_SOURCE.as_str(), 1),
        ],
        "code",
        Some(SERVED),
    )
}

#[test]
fn a_first_build_or_new_code_rebuilds_both_units() {
    let every = BTreeSet::from([PARCEL_UNIT, ADMIN_UNIT]);
    assert_eq!(units_to_rebuild(None, &pins(1, 1, 1), "code"), every);
    assert_eq!(
        units_to_rebuild(Some(&at(1, 1, 1)), &pins(1, 1, 1), "new code"),
        every
    );
}

#[test]
fn a_unit_is_rebuilt_when_its_own_input_moved() {
    let base = at(1, 1, 1);
    assert!(units_to_rebuild(Some(&base), &pins(1, 1, 1), "code").is_empty());
    assert_eq!(
        units_to_rebuild(Some(&base), &pins(2, 1, 1), "code"),
        BTreeSet::from([PARCEL_UNIT])
    );
    assert_eq!(
        units_to_rebuild(Some(&base), &pins(1, 2, 1), "code"),
        BTreeSet::from([ADMIN_UNIT])
    );
}

#[test]
fn a_code_change_moves_both_units_and_a_new_edition_the_parcels() {
    let base = at(1, 1, 1);
    assert_eq!(
        units_to_rebuild(Some(&base), &pins(1, 1, 2), "code"),
        BTreeSet::from([PARCEL_UNIT, ADMIN_UNIT])
    );
    let mut parcels = pins(1, 1, 1);
    parcels.insert(BOUNDARY_TABLE.to_string(), 2);
    assert_eq!(
        units_to_rebuild(Some(&base), &parcels, "code"),
        BTreeSet::from([PARCEL_UNIT])
    );
}

#[test]
fn a_new_lineage_moves_the_parcels_and_a_new_land_file_alone_nothing() {
    let base = at(1, 1, 1);
    for (input, rebuilt) in [
        (LINEAGE_SOURCE, BTreeSet::from([PARCEL_UNIT])),
        (LINEAGE_RUN_SOURCE, BTreeSet::from([PARCEL_UNIT])),
        (HISTORY_SOURCE, BTreeSet::new()),
        (LEDGER_SOURCE, BTreeSet::new()),
    ] {
        let mut moved = pins(1, 1, 1);
        moved.insert(input.to_string(), 2);
        assert_eq!(
            units_to_rebuild(Some(&base), &moved, "code"),
            rebuilt,
            "{input}"
        );
    }
}

#[test]
fn a_release_is_held_to_the_last_one_of_its_edition_or_an_earlier_one() {
    let release = |version_seq: i64, edition: &str| (version_seq, edition.to_owned());
    let releases = [
        release(11, "synthetic__parcel-209909"),
        release(10, SERVED),
        release(9, SERVED),
    ];
    assert_eq!(
        release_to_keep(&releases, "synthetic__parcel-209909"),
        Some(11)
    );
    assert_eq!(release_to_keep(&releases, SERVED), Some(10));
    // Nothing older is left to hold it to: the newest.
    assert_eq!(release_to_keep(&releases[..1], SERVED), Some(11));
    assert_eq!(release_to_keep(&[], SERVED), None);
}

#[test]
fn a_region_only_an_earlier_release_holds_is_built_too() {
    let of = |regions: &[&str]| {
        regions
            .iter()
            .map(|region| (*region).to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        regions_to_build(of(&["29", "46"]).iter(), of(&["12", "29"])),
        of(&["12", "29", "46"]).into_iter().collect()
    );
    let releases = [
        (12, SERVED.to_owned()),
        (11, "synthetic__parcel-209909".to_owned()),
    ];
    assert_eq!(releases_past(&releases, SERVED), [11]);
    assert!(ensure_every_row_compared("the bridge", 3, 3).is_ok());
    assert!(ensure_every_row_compared("the bridge", 4, 3).is_err());
}
