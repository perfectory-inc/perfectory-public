//! What was sold inside the industrial complexes themselves, of `GET /v1/deals?complex_ids=`: of the deals the lane found
//! a parcel for inside each of them (`complex-deal`), those that are inside the ones asked for.
//!
//! A deal is inside when every parcel it may be on is. The count and the prices are of the parcels the government's own
//! record says are industrial complex land; those a boundary alone takes in are counted apart: a drawn boundary is not trusted alone.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use anyhow::Context as _;
use arrow_array::types::Int64Type;
use arrow_array::Array as _;
use foundation_contracts::deals::{by_year, DealKind, YearDeals, ZoneGroup};
use foundation_serving_files::{read::Keys, shape::texts};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    deal_rows::{listed, shown, Row, FIGURES},
    deals::Deal,
    serving::{numbers, truths, Reading, COMPLEX_DEAL},
};

/// The deals inside the complexes, the cancelled ones left out, each once.
///
/// A deal's parcel is worked out from its masked lot number, its area and its building, and one it may be on outside the
/// complexes leaves it out. One no parcel fits is in no count here, only in those of the 법정동.
#[derive(Debug, Serialize, ToSchema)]
pub struct InsideDeals {
    /// How many are on parcels the government's record (토지이용계획) says are industrial complex land: every year's.
    pub deal_count: i64,
    /// Those by year, the oldest first; a year without one is left out.
    pub years: Vec<YearDeals>,
    /// Those of the year asked for, at most 1,000, or the newest 20: the newest first.
    pub deals: Vec<Deal>,
    /// How many more the boundary alone takes in: no government record says their parcels are. In no figure above.
    pub boundary_only_count: i64,
    /// How many more may be inside: some of the parcels each may be on are. In no figure above.
    pub unknown_place_count: i64,
    /// Those of the complexes asked for that have no boundary: nothing here is of them.
    pub undrawn_complex_ids: Vec<String>,
}

/// Where a deal with a parcel inside the complexes asked for is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Where {
    /// Inside them, as the government's record says too.
    Inside,
    /// Inside them by their boundaries alone.
    WithinBoundary,
    /// Inside them or not.
    Unknown,
}

/// The deals of `kind` inside the complexes `ids`; those of `year` or the newest listed, and of `zone` alone when it is
/// given, the figures too. With them the 법정동 codes of the deals inside, of every kind and zoning, the one with the most
/// first. None when no complex asked for has a boundary, and before the edition has the deals inside them.
///
/// # Errors
/// A file cannot be read.
pub async fn inside(
    reading: &Reading,
    ids: &BTreeSet<String>,
    kind: DealKind,
    (year, zone): (Option<i32>, Option<ZoneGroup>),
) -> anyhow::Result<Option<(InsideDeals, Vec<String>)>> {
    let complexes = &reading.open().complexes;
    let (drawn, undrawn): (Vec<&String>, Vec<&String>) =
        ids.iter().partition(|id| complexes.edges(id).is_some());
    if drawn.is_empty() || !reading.has(COMPLEX_DEAL) {
        return Ok(None);
    }
    let wanted = drawn.iter().map(|id| Keys::Under(format!("{id}/")));
    let columns = [&FIGURES[..], &["code", "nth", "official", "within"]].concat();
    let read = reading
        .rows(COMPLEX_DEAL, wanted.collect(), &columns)
        .await?;
    let rows = Row::all(&read)?;
    // One that may be in two of them has a row with each: its kind and day, its 법정동 and its turn there tell it.
    let mut found = BTreeMap::new();
    let mut each = rows.iter();
    for rows in &read {
        let (codes, turns) = (texts(rows, "code")?, numbers::<Int64Type>(rows, "nth")?);
        let (official, within) = (truths(rows, "official")?, texts(rows, "within")?);
        for (at, row) in each.by_ref().take(rows.num_rows()).enumerate() {
            let of_day = row.key.rsplit_once('/').context("a key of no complex")?.1;
            let place = if !(within.is_valid(at) && takes_in(&drawn, within.value(at))) {
                Where::Unknown
            } else if official.value(at) {
                Where::Inside
            } else {
                Where::WithinBoundary
            };
            found.insert((of_day, codes.value(at), turns.value(at)), (row, place));
        }
    }

    let mut dongs: BTreeMap<&str, usize> = BTreeMap::new();
    for ((_, code, _), (_, place)) in &found {
        if *place == Where::Inside {
            *dongs.entry(*code).or_default() += 1;
        }
    }
    let mut dongs: Vec<_> = dongs.into_iter().collect();
    dongs.sort_by_key(|(_, deals)| Reverse(*deals));

    let asked = found.iter().filter(|((of_day, ..), (row, _))| {
        of_day.starts_with(kind.letter()) && zone.is_none_or(|zone| row.deal.zone == zone)
    });
    let asked: Vec<(&Row<'_>, Where)> = asked.map(|(_, found)| *found).collect();
    let at = |wanted: Where| {
        let at = asked.iter().filter(move |(_, place)| *place == wanted);
        at.map(|(row, _)| *row)
    };
    let counted = |place: Where| i64::try_from(at(place).count());
    let inside = InsideDeals {
        deal_count: counted(Where::Inside)?,
        years: by_year(at(Where::Inside).map(|row| &row.deal)),
        deals: shown(reading, COMPLEX_DEAL, &listed(at(Where::Inside), year)).await?,
        boundary_only_count: counted(Where::WithinBoundary)?,
        unknown_place_count: counted(Where::Unknown)?,
        undrawn_complex_ids: undrawn.into_iter().cloned().collect(),
    };
    let dongs = dongs.into_iter().map(|(code, _)| code.to_owned());
    Ok(Some((inside, dongs.collect())))
}

/// Whether the complexes `asked` take in every parcel a deal may be on: of each set of `within`, which a blank parts from
/// the next, one is among them.
fn takes_in(asked: &[&String], within: &str) -> bool {
    let mut sets = within.split(' ');
    sets.all(|set| {
        set.split(',')
            .any(|id| asked.iter().any(|asked| *asked == id))
    })
}
