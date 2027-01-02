//! `GET /v1/places/{place_id}/nearby`: the nearest facilities to a parcel, the stores around it and the highway access
//! points of its 시군구. Computed from the facilities' file when asked, by the rules of
//! `foundation_publisher_silver::nearby_facilities`.

use std::collections::BTreeMap;

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use foundation_publisher_silver::nearby_facilities::{
    POINT_FILES, UNIVERSITY,
};
use geo::{Distance as _, Geodesic, Point};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
const STORE_REACHES_METRES: [u32; 3] = [500, 1000, 3000];
const RECORD_BOUND: u32 = 20;

use crate::{
    places::{parcel_of, with, with_copy},
    refusal::Refusal,
    AppState,
};

/// The file's tables.
#[derive(Debug, Deserialize)]
pub struct NearbyCopy {
    facilities: String,
    stores: String,
    highway_access_points: String,
}

impl NearbyCopy {
    /// Every table of the file: one without any of them is not served.
    pub fn tables(&self) -> [&str; 3] {
        [&self.facilities, &self.stores, &self.highway_access_points]
    }
}

/// How far the stores are asked for.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct NearbyParams {
    /// Count the stores within this many metres alone, in a straight line from the parcel's point: a whole number from
    /// 1 to 3000. Without it, within 500, 1000 and 3000.
    // Text, so a number that is not one is refused in this service's words.
    #[param(value_type = Option<u32>, minimum = 1, maximum = 3000)]
    pub store_reach_m: Option<String>,
}

/// What is near a parcel, measured from the point inside it a map marker stands on (`lat`, `lon` of the place).
#[derive(Debug, Serialize, ToSchema)]
pub struct Nearby {
    /// Whether the parcel's point is known. False: where the parcel is, is not known yet, which does not say there is
    /// nothing near it; `nearest` and `stores` are empty.
    pub located: bool,
    /// The nearest facility of each kind, in the order `airport`, `railway_station`, `subway_station`, `school`,
    /// `university`.
    pub nearest: Vec<NearestFacility>,
    /// The stores (상가) around the parcel's point, within each reach a visitor may pick, the nearest reach first; with
    /// `store_reach_m`, within that one alone.
    pub stores: Vec<StoresWithin>,
    /// The highway access points (고속도로 출입시설) of the parcel's 시군구, whether or not its point is known.
    pub highway_access_points: HighwayAccessPoints,
}

/// The facility of one kind nearest to the parcel.
#[derive(Debug, Serialize, ToSchema)]
pub struct NearestFacility {
    /// `airport`, `railway_station`, `subway_station`, `school` (an elementary, middle or high school) or `university`.
    pub kind: String,
    /// Its name in its source.
    pub name: Option<String>,
    /// A subway station's line, a school's level, a university's kind.
    pub detail: Option<String>,
    /// The distance on the WGS 84 spheroid in metres.
    pub distance_m: i64,
}

/// How many stores lie within one reach of the parcel.
#[derive(Debug, Serialize, ToSchema)]
pub struct StoresWithin {
    /// How far from the parcel's point they are counted, in metres.
    pub reach_m: u32,
    /// How many there are.
    pub count: i64,
}

/// The highway access points of a 시군구.
#[derive(Debug, Serialize, ToSchema)]
pub struct HighwayAccessPoints {
    /// How many there are.
    pub total: usize,
    /// The first 20 by line and name.
    pub records: Vec<HighwayAccessPoint>,
}

/// One highway access point.
#[derive(Debug, Serialize, ToSchema)]
pub struct HighwayAccessPoint {
    /// The highway.
    pub route_name: Option<String>,
    /// The access point.
    pub facility_name: Option<String>,
}

/// What is near a parcel.
///
/// # Errors
/// A reach that is not one (400), no such parcel standing today (404), or a copy did not answer or is not there yet (503).
#[utoipa::path(
    get,
    path = "/v1/places/{place_id}/nearby",
    security(()),
    params(("place_id" = String, Path, description = "A parcel's place id"), NearbyParams),
    responses(
        (status = 200, description = "The nearest facilities, the stores around and the highway access points; `located` false when the parcel's point is not known yet", body = Nearby),
        (status = 400, description = "`store_reach_m` is not a whole number from 1 to 3000"),
        (status = 404, description = "No such place, or not a parcel standing today"),
        (status = 503, description = "The registry copy or the facilities' file is missing or did not answer")
    )
)]
pub async fn nearby(
    State(state): State<AppState>,
    Path(place_id): Path<String>,
    Query(params): Query<NearbyParams>,
) -> Result<Json<Nearby>, Refusal> {
    let reaches = params
        .store_reach_m
        .as_deref()
        .map_or_else(|| Ok(STORE_REACHES_METRES.to_vec()), reach_of)?;
    let (pnu, point) = with_copy(&state, move |state, connection| {
        parcel_of(connection, state, &place_id)
    })
    .await?
    .ok_or_else(|| Refusal(StatusCode::NOT_FOUND, "no such parcel".to_owned()))?;
    with(&state, &state.nearby, move |state, connection| {
        near(connection, &state.nearby_tables, &pnu, point, &reaches)
    })
    .await
    .map(Json)
}

/// The one reach asked for. Written one way only (no sign, no leading zero), as each spelling is an address of its own
/// to the CDN.
fn reach_of(asked: &str) -> Result<Vec<u32>, Refusal> {
    let farthest = STORE_REACHES_METRES.into_iter().fold(0, u32::max);
    asked
        .parse()
        .ok()
        .filter(|reach: &u32| (1..=farthest).contains(reach) && reach.to_string() == asked)
        .map(|reach| vec![reach])
        .ok_or_else(|| {
            Refusal(
                StatusCode::BAD_REQUEST,
                format!("store_reach_m must be a whole number of metres from 1 to {farthest}"),
            )
        })
}

/// What is near the parcel `pnu` whose point (latitude, longitude) is `point`, the stores within each of `reaches`.
fn near(
    connection: &duckdb::Connection,
    tables: &NearbyCopy,
    pnu: &str,
    point: Option<(f64, f64)>,
    reaches: &[u32],
) -> anyhow::Result<Nearby> {
    let (nearest, stores) = match point {
        Some(point) => (
            nearest_of(connection, &tables.facilities, point)?,
            stores_around(connection, &tables.stores, point, reaches)?,
        ),
        None => (Vec::new(), Vec::new()),
    };
    // The file and a parcel's current code both say the 시군구 by the code in force.
    let mut records = connection
        .prepare(&format!(
            "SELECT route_name, facility_name FROM {} WHERE sigungu = left(?, 5) ORDER BY ALL",
            tables.highway_access_points
        ))?
        .query_map([pnu], |row| {
            Ok(HighwayAccessPoint {
                route_name: row.get(0)?,
                facility_name: row.get(1)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let total = records.len();
    records.truncate(RECORD_BOUND as usize);
    Ok(Nearby {
        located: point.is_some(),
        nearest,
        stores,
        highway_access_points: HighwayAccessPoints { total, records },
    })
}

/// The nearest facility of each kind to (`lat`, `lon`), exactly on the spheroid; an equal distance goes to the smaller
/// `row_key`.
///
/// The query measures on a plane, whose error inside Korea is under half a percent, and keeps every facility within two
/// percent of its kind's nearest: the true nearest is always among them.
fn nearest_of(
    connection: &duckdb::Connection,
    table: &str,
    (lat, lon): (f64, f64),
) -> anyhow::Result<Vec<NearestFacility>> {
    let mut statement = connection.prepare(&format!(
        "SELECT kind, row_key, name, detail, lat, lon FROM ( \
           SELECT *, sqrt(pow(111000 * (lat - ?1), 2) + pow(111320 * cos(radians((lat + ?1) / 2)) * (lon - ?2), 2)) AS d \
           FROM {table}) \
         QUALIFY d <= 1.02 * min(d) OVER (PARTITION BY kind) + 1"
    ))?;
    let mut rows = statement.query(duckdb::params![lat, lon])?;
    let mut nearest: BTreeMap<String, (f64, [Option<String>; 3])> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let at = Point::new(row.get(5)?, row.get(4)?);
        let found = (
            Geodesic.distance(Point::new(lon, lat), at),
            [row.get(1)?, row.get(2)?, row.get(3)?],
        );
        let kind: String = row.get(0)?;
        let nearer = nearest.get(&kind).is_none_or(|held| {
            found
                .0
                .total_cmp(&held.0)
                .then_with(|| found.1.cmp(&held.1))
                .is_lt()
        });
        if nearer {
            nearest.insert(kind, found);
        }
    }
    let kinds = POINT_FILES
        .iter()
        .map(|file| file.key)
        .chain([UNIVERSITY.0]);
    Ok(kinds
        .filter_map(|kind| {
            let (metres, [_, name, detail]) = nearest.remove(kind)?;
            // A distance inside Korea is under a million metres.
            #[allow(clippy::cast_possible_truncation)]
            let distance_m = metres.round() as i64;
            Some(NearestFacility {
                kind: kind.to_owned(),
                name,
                detail,
                distance_m,
            })
        })
        .collect())
}

/// The stores within each of `reaches` (metres) of (`lat`, `lon`), read once for the farthest.
///
/// Over so short a reach the spheroid is flat to about a metre at three kilometres and a few centimetres at 500 m: what a
/// degree is worth here is measured on it, and the points are told apart on that plane.
fn stores_around(
    connection: &duckdb::Connection,
    table: &str,
    (lat, lon): (f64, f64),
    reaches: &[u32],
) -> anyhow::Result<Vec<StoresWithin>> {
    const STEP: f64 = 0.001;
    let here = Point::new(lon, lat);
    let north = Geodesic.distance(here, Point::new(lon, lat + STEP)) / STEP;
    let east = Geodesic.distance(here, Point::new(lon + STEP, lat)) / STEP;
    let farthest = reaches.iter().copied().map(f64::from).fold(0.0, f64::max);
    let counts = reaches
        .iter()
        .copied()
        .map(f64::from)
        .map(|reach| {
            format!(
                "CAST(coalesce(sum(stores) FILTER (squared <= {}), 0) AS BIGINT)",
                reach * reach
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    Ok(connection.query_row(
        &format!(
            "SELECT {counts} FROM ( \
               SELECT stores, pow((lat - ?) * ?, 2) + pow((lon - ?) * ?, 2) AS squared FROM {table} \
               WHERE lat BETWEEN ? AND ? AND lon BETWEEN ? AND ?)"
        ),
        duckdb::params![
            lat,
            north,
            lon,
            east,
            lat - farthest / north,
            lat + farthest / north,
            lon - farthest / east,
            lon + farthest / east
        ],
        |row| {
            reaches
                .iter()
                .enumerate()
                .map(|(at, &reach_m)| {
                    Ok(StoresWithin {
                        reach_m,
                        count: row.get(at)?,
                    })
                })
                .collect()
        },
    )?)
}
