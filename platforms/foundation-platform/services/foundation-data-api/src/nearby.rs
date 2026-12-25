//! `GET /v1/places/{place_id}/nearby`: the nearest facilities to a parcel, the stores around it and the highway access
//! points of its 시군구. Computed from the facilities' file when asked, by the rules of
//! `foundation_publisher_silver::nearby_facilities`.

use std::collections::BTreeMap;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use foundation_publisher_silver::nearby_facilities::{
    store_cells_around, POINT_FILES, RECORD_BOUND, UNIVERSITY,
};
use geo::{Distance as _, Geodesic, Point};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{
    places::{place_of, with, with_copy},
    search::Refusal,
    AppState,
};

/// The file's tables.
#[derive(Debug, Deserialize)]
pub struct NearbyCopy {
    facilities: String,
    store_cells: String,
    highway_access_points: String,
}

impl NearbyCopy {
    /// Every table of the file: one without any of them is not served.
    pub fn tables(&self) -> [&str; 3] {
        [
            &self.facilities,
            &self.store_cells,
            &self.highway_access_points,
        ]
    }
}

/// What is near a parcel, measured from the point inside it a map marker stands on (`lat`, `lon` of the place).
#[derive(Debug, Serialize, ToSchema)]
pub struct Nearby {
    /// Whether the parcel's point is known. False: where the parcel is, is not known yet, which does not say there is
    /// nothing near it; `nearest` is empty and `store_count` null.
    pub located: bool,
    /// The nearest facility of each kind, in the order `airport`, `railway_station`, `subway_station`, `school`,
    /// `university`.
    pub nearest: Vec<NearestFacility>,
    /// The stores (상가) in the H3 cells of resolution 9 within two rings of the parcel's: about 2 km² around it.
    pub store_count: Option<i64>,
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
/// No such parcel standing today (404), or a copy did not answer or is not there yet (503).
#[utoipa::path(
    get,
    path = "/v1/places/{place_id}/nearby",
    security(()),
    params(("place_id" = String, Path, description = "A parcel's place id")),
    responses(
        (status = 200, description = "The nearest facilities, the stores around and the highway access points; `located` false when the parcel's point is not known yet", body = Nearby),
        (status = 404, description = "No such place, or not a parcel standing today"),
        (status = 503, description = "The registry copy or the facilities' file is missing or did not answer")
    )
)]
pub async fn nearby(
    State(state): State<AppState>,
    Path(place_id): Path<String>,
) -> Result<Json<Nearby>, Refusal> {
    let (pnu, point) = with_copy(&state, move |state, connection| {
        Ok(place_of(connection, state, &place_id)?
            .filter(|place| place.document.is_some())
            .and_then(|place| Some((place.current_code?, place.lat.zip(place.lon)))))
    })
    .await?
    .ok_or_else(|| Refusal(StatusCode::NOT_FOUND, "no such parcel".to_owned()))?;
    with(&state, &state.nearby, move |state, connection| {
        near(connection, &state.nearby_tables, &pnu, point)
    })
    .await
    .map(Json)
}

/// What is near the parcel `pnu` whose point (latitude, longitude) is `point`.
fn near(
    connection: &duckdb::Connection,
    tables: &NearbyCopy,
    pnu: &str,
    point: Option<(f64, f64)>,
) -> anyhow::Result<Nearby> {
    let (nearest, store_count) = match point {
        Some(point) => (
            nearest_of(connection, &tables.facilities, point)?,
            Some(stores_around(connection, &tables.store_cells, point)?),
        ),
        None => (Vec::new(), None),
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
        store_count,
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

/// The stores in the cells counted for (`lat`, `lon`).
fn stores_around(
    connection: &duckdb::Connection,
    table: &str,
    (lat, lon): (f64, f64),
) -> anyhow::Result<i64> {
    let cells = store_cells_around(lat, lon)?
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    Ok(connection.query_row(
        &format!(
            "SELECT CAST(coalesce(sum(stores), 0) AS BIGINT) FROM {table} WHERE cell IN ({cells})"
        ),
        [],
        |row| row.get(0),
    )?)
}
