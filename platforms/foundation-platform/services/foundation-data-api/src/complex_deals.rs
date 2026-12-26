//! What was sold inside the industrial complexes themselves, of `GET /v1/deals?complex_ids=`: worked out when asked
//! from the complexes' boundaries, for which complex a parcel is in is written nowhere.
//!
//! A deal is inside when every parcel it may be on is. The count and the prices are of the parcels the government's own
//! record says are industrial complex land; those a boundary alone takes in are counted apart: a drawn boundary is not trusted alone.

use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    deals::{deals_of, priced, years_of, Deal, YearDeals, ZoneGroup},
    places::{crosses, holds},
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

/// The deals of `kind` inside the complexes `ids` (separated by commas), from the part `placed` of the deals' copy and
/// the boundaries' `edges`; those of the year `listed` names or the newest listed, and of its zoning alone when it names
/// one, the figures too. With them the 법정동 codes of the deals inside, of every kind and zoning. `None` before the
/// deals' lane has written the part, or when none of the complexes has a boundary.
///
/// # Errors
/// A copy cannot be read.
pub fn inside(
    connection: &duckdb::Connection,
    [placed, edges]: [&str; 2],
    kind: &str,
    ids: &str,
    (year, zone): (Option<i32>, Option<ZoneGroup>),
) -> anyhow::Result<Option<(InsideDeals, Vec<String>)>> {
    if !holds(connection, placed)? {
        return Ok(None);
    }
    connection.execute(
        &format!(
            "CREATE OR REPLACE TEMP TABLE asked_edges AS SELECT e.* FROM {edges} e \
             WHERE list_contains(string_split(?, ','), e.complex_id)"
        ),
        [ids],
    )?;
    let undrawn = connection
        .prepare(
            "SELECT DISTINCT id FROM (SELECT unnest(string_split(?, ',')) AS id) \
             WHERE id NOT IN (SELECT complex_id FROM asked_edges) ORDER BY id",
        )?
        .query_map([ids], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    let drawn: bool =
        connection.query_row("SELECT count(*) > 0 FROM asked_edges", [], |row| row.get(0))?;
    if !drawn {
        return Ok(None);
    }
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE standing AS \
           SELECT row_number() OVER () AS deal, legal_dong_code AS code, {zone_of} AS zone, * EXCLUDE (legal_dong_code) \
           FROM {placed}; \
         CREATE OR REPLACE TEMP TABLE touching AS \
           WITH spots AS (SELECT deal, candidates, unnest(spots, recursive := true) FROM standing), \
           points AS ( \
             SELECT DISTINCT lon, lat FROM spots \
             WHERE lat BETWEEN (SELECT min(y1) FROM asked_edges) AND (SELECT max(y2) FROM asked_edges)), \
           inside AS ( \
             SELECT DISTINCT lon, lat FROM ( \
               SELECT p.lon, p.lat FROM points p JOIN asked_edges e ON {crossing} \
               GROUP BY p.lon, p.lat, e.complex_id HAVING count(*) % 2 = 1)), \
           places AS ( \
             SELECT s.deal, any_value(s.candidates) AS candidates, bool_and(s.official) AS official, \
                    count(i.lon) AS held, any_value(s.lots) AS lots \
             FROM spots s LEFT JOIN inside i ON i.lon = s.lon AND i.lat = s.lat GROUP BY s.deal, s.candidate) \
           SELECT deal, bool_and(official) AS official, \
                  coalesce(count(*) FILTER (WHERE held = lots) = any_value(candidates), false) AS within \
           FROM places GROUP BY deal HAVING sum(held) > 0; \
         CREATE OR REPLACE TEMP TABLE of_kind AS \
           SELECT s.*, t.within, t.official FROM standing s JOIN touching t ON t.deal = s.deal \
           WHERE s.kind = '{kind}' AND {of_zone}; \
         CREATE OR REPLACE TEMP TABLE asked AS SELECT *, {priced} FROM of_kind WHERE within AND official;",
        zone_of = ZoneGroup::sql(),
        priced = priced(&format!("'{kind}' = 'land'")),
        of_zone = ZoneGroup::kept(zone),
        crossing = crosses("p.lon", "p.lat"),
    ))?;
    let (deal_count, boundary_only_count, unknown_place_count) = connection.query_row(
        "SELECT count(*) FILTER (WHERE within AND official), count(*) FILTER (WHERE within AND NOT official), \
                count(*) FILTER (WHERE NOT within) FROM of_kind",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let dongs = connection
        .prepare(
            "SELECT s.code FROM standing s JOIN touching t ON t.deal = s.deal WHERE t.within AND t.official \
             GROUP BY s.code ORDER BY count(*) DESC, s.code",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let inside = InsideDeals {
        deal_count,
        years: years_of(connection, "true")?,
        deals: deals_of(connection, year, "true")?,
        boundary_only_count,
        unknown_place_count,
        undrawn_complex_ids: undrawn,
    };
    Ok(Some((inside, dongs)))
}
