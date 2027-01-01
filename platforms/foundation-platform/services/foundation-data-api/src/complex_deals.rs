//! What was sold inside the industrial complexes themselves, of `GET /v1/deals?complex_ids=`: worked out when asked
//! from the complexes' boundaries, for which complex a parcel is in is written nowhere.
//!
//! A deal is inside when every parcel it may be on is. The count and the prices are of the parcels the government's own
//! record says are industrial complex land; those a boundary alone takes in are counted apart: a drawn boundary is not trusted alone.

use std::collections::BTreeSet;

use foundation_contracts::deals::{YearDeals, ZoneGroup};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    complexes::Complexes,
    copy::holds,
    deals::{deals_of, kept, years_of, Deal},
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

/// The boundaries of the complexes asked for.
pub struct Drawn {
    edges: Vec<(String, [f64; 4])>,
    /// Those without one.
    undrawn: Vec<String>,
}

impl Drawn {
    /// Those of the complexes `ids`; none when none of them has a boundary.
    pub fn of(complexes: &Complexes, ids: &BTreeSet<String>) -> Option<Self> {
        let (mut edges, mut undrawn) = (Vec::new(), Vec::new());
        for id in ids {
            match complexes.edges(id) {
                Some(of_one) => edges.extend(of_one.iter().map(|edge| (id.clone(), *edge))),
                None => undrawn.push(id.clone()),
            }
        }
        (!edges.is_empty()).then_some(Self { edges, undrawn })
    }
}

/// Whether a line east from the point `lon`, `lat` crosses an edge, as SQL: by the even-odd rule it crosses the boundary it
/// is inside of an odd number of times. An edge holds its south end and not its north, so a point on the line two
/// complexes share is never in both.
fn crosses(lon: &str, lat: &str) -> String {
    format!("y1 <= {lat} AND y2 > {lat} AND x1 + ({lat} - y1) / (y2 - y1) * (x2 - x1) > {lon}")
}

/// The deals of `kind` inside the boundaries `drawn`, from the part `placed` of the deals' copy; those of `year` or the
/// newest listed, and of `zone` alone when it is given, the figures too. With them the 법정동 codes of the deals inside,
/// of every kind and zoning. `None` before the deals' lane has written the part.
///
/// # Errors
/// The copy cannot be read.
pub fn inside(
    connection: &duckdb::Connection,
    placed: &str,
    drawn: Drawn,
    kind: &str,
    (year, zone): (Option<i32>, Option<ZoneGroup>),
) -> anyhow::Result<Option<(InsideDeals, Vec<String>)>> {
    if !holds(connection, placed)? {
        return Ok(None);
    }
    connection.execute_batch(
        "CREATE TEMP TABLE asked_edges (complex_id VARCHAR, x1 DOUBLE, y1 DOUBLE, x2 DOUBLE, y2 DOUBLE);",
    )?;
    let mut edges = connection.appender("asked_edges")?;
    for (id, [x1, y1, x2, y2]) in &drawn.edges {
        edges.append_row(duckdb::params![id, x1, y1, x2, y2])?;
    }
    drop(edges);
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE standing AS \
           SELECT place AS deal, legal_dong_code AS code, * EXCLUDE (legal_dong_code) FROM {placed}; \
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
         CREATE OR REPLACE TEMP TABLE asked AS SELECT * FROM of_kind WHERE within AND official;",
        of_zone = kept(zone),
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
        deals: deals_of(connection, "asked", year, "true")?,
        boundary_only_count,
        unknown_place_count,
        undrawn_complex_ids: drawn.undrawn,
    };
    Ok(Some((inside, dongs)))
}
