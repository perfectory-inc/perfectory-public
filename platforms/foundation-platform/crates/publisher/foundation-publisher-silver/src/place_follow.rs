//! When the rows a table put on places are asked about again.
//!
//! Where a row stands is an answer of the inputs the resolver reads ([`PlacePins`]). A load writes down the inputs its
//! table's rows were placed by ([`record`]); one that finds an input moved since ([`last_placed`]) asks about every row
//! again and appends those that stand elsewhere now.
//!
//! Every row, not the ones a move is thought to reach: reading the inputs is what takes the time, and a rule that picks
//! the rows misses each way to move it does not name (a new road address, a lot the register corrected, a code whose
//! day came).

use chrono::{DateTime, NaiveDateTime, Utc};

use crate::place_identity_stage::{PlacePins, CODE_VERSION};

/// What a record begins with, beside the objects a commit records.
const RECORD: &str = "follow:";
const INSTANT: &str = "%Y%m%dT%H%M%SZ";

/// What a table's rows are placed by, each kind reading the inputs of the one before it too.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlacedBy {
    /// A 법정동's names: the codes in force and the names of the 법정동 and the 행정동.
    Area,
    /// A lot's code: the parcel edition the map serves.
    Lot,
    /// An address: the register's titles and the official road addresses.
    Address,
}

impl PlacedBy {
    /// The inputs at `pins`, as a load writes them down.
    #[must_use]
    pub fn inputs(self, pins: &PlacePins) -> String {
        let area = format!(
            "codes={}+names={}+administrative={}",
            pins.code_current, pins.dong_names, pins.administrative_dongs
        );
        if self == Self::Area {
            return area;
        }
        let lot = format!("{area}+parcels={}", pins.served_snapshot_id);
        if self == Self::Lot {
            return lot;
        }
        format!(
            "{lot}+titles={}+road_addresses={}",
            pins.titles, pins.road_addresses
        )
    }
}

/// The record that a table's rows are placed by `inputs` ([`PlacedBy::inputs`]) and the resolver's present rule; `at`
/// orders the records.
#[must_use]
pub fn record(inputs: &str, at: DateTime<Utc>) -> String {
    format!("{RECORD}{inputs}@{}@{CODE_VERSION}", at.format(INSTANT))
}

/// The inputs a table's rows were last placed by, of what its commits record.
///
/// `None` also when another version of the resolver's rule placed them, which a rule that reads more places again.
#[must_use]
pub fn last_placed<'a>(recorded: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    recorded
        .into_iter()
        .filter_map(|identity| {
            // A run under a new code version writes that version after the rule (`code_change::recorded_as`).
            let mut parts = identity.strip_prefix(RECORD)?.split('@');
            let (inputs, at, rule) = (parts.next()?, parts.next()?, parts.next()?);
            NaiveDateTime::parse_from_str(at, INSTANT).ok()?;
            Some((at, inputs, rule))
        })
        .max()
        .filter(|(_, _, rule)| *rule == CODE_VERSION)
        .map(|(_, inputs, _)| inputs)
}

#[cfg(test)]
mod tests {
    use anyhow::Context;
    use chrono::TimeZone;

    use super::{last_placed, record, PlacedBy, CODE_VERSION};
    use crate::place_identity_stage::PlacePins;

    fn pins() -> PlacePins {
        PlacePins {
            code_changes: 1,
            code_current: 2,
            dong_names: 3,
            parcels: 4,
            titles: 5,
            road_addresses: 6,
            administrative_dongs: 7,
            served_snapshot_id: "parcel-209901".to_owned(),
        }
    }

    #[test]
    fn a_move_of_an_input_asks_about_the_rows_placed_by_it_and_no_others() {
        type Move = fn(&mut PlacePins);
        let kinds = [PlacedBy::Area, PlacedBy::Lot, PlacedBy::Address];
        let cases: [(Move, &[PlacedBy]); 8] = [
            (|pins| pins.code_current = 9, &kinds),
            (|pins| pins.dong_names = 9, &kinds),
            (|pins| pins.administrative_dongs = 9, &kinds),
            (|pins| pins.served_snapshot_id.push('x'), &kinds[1..]),
            (|pins| pins.titles = 9, &kinds[2..]),
            (|pins| pins.road_addresses = 9, &kinds[2..]),
            // Another edition beside the served one, and a recorded change the codes in force do not follow yet.
            (|pins| pins.parcels = 9, &[]),
            (|pins| pins.code_changes = 9, &[]),
        ];
        for (case, (change, asked)) in cases.into_iter().enumerate() {
            let mut moved = pins();
            change(&mut moved);
            for kind in kinds {
                let differs = kind.inputs(&moved) != kind.inputs(&pins());
                assert_eq!(differs, asked.contains(&kind), "case {case}, {kind:?}");
            }
        }
    }

    #[test]
    fn the_newest_record_says_what_the_rows_were_last_placed_by() -> anyhow::Result<()> {
        let day = |day| {
            chrono::Utc
                .with_ymd_and_hms(2099, 1, day, 1, 2, 3)
                .single()
                .context("an instant")
        };
        let inputs = PlacedBy::Address.inputs(&pins());
        let (older, newest) = (record("codes=9", day(1)?), record(&inputs, day(2)?));
        assert_eq!(
            newest,
            format!("follow:{inputs}@20990102T010203Z@{CODE_VERSION}")
        );
        // The records before this shape name one table at a snapshot, whose number sorts after any instant.
        let former = "follow:silver.legal_dong_code_change@42@20990103T000000Z@5";
        let recorded = ["bronze/x.csv", newest.as_str(), former, older.as_str()];
        assert_eq!(last_placed(recorded), Some(inputs.as_str()));
        assert_eq!(last_placed(["bronze/x.csv", former]), None);
        // A run under a new code version adds that version; the rows are placed all the same.
        let rebuilt = format!("{newest}@{}", "1".repeat(64));
        assert_eq!(last_placed([rebuilt.as_str()]), Some(inputs.as_str()));
        // Rows another version of the rule placed are asked about again, whatever they were placed by.
        let other_rule = format!("follow:{inputs}@20990104T000000Z@another");
        assert_eq!(last_placed([newest.as_str(), other_rule.as_str()]), None);
        Ok(())
    }
}
