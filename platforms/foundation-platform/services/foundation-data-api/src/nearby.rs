//! `GET /v1/parcels/{asked}/nearby`: the nearest facilities to a parcel, the stores around it and the highway access
//! points of its 시군구. All that may be near one lies in memory, and what is near this one is measured when asked.

use std::collections::BTreeMap;

use anyhow::ensure;
use arrow_array::{Array as _, Float64Array, Int64Array, RecordBatch, StringArray};
use axum::{
    extract::{Path, Query},
    http::StatusCode,
    response::Response,
    Extension,
};
use foundation_serving_files::shape::{texts, KEY};
use geo::{Distance as _, Geodesic, Point};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{
    parcel::route::{no_such_parcel, standing, Asked},
    refusal::Refusal,
    routes::{told, Named},
    serving::{numbers, Of, Reading, Table, FACILITY, HIGHWAY_ACCESS, STORE},
};

/// The stores around a parcel are counted within each of these many metres of its point, the nearest reach first: the
/// visitor picks one.
const STORE_REACHES_METRES: [u32; 3] = [500, 1000, 3000];
/// At most this many highway access points are told; how many there are always is.
const RECORD_BOUND: usize = 20;
/// A metre, where the earth's radius is one.
const METRE: f64 = 1.0 / 6_371_008.8;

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

/// What is near a parcel, measured from the point inside it a map marker stands on (`lat`, `lon` of the parcel).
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
#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct HighwayAccessPoints {
    /// How many there are.
    pub total: usize,
    /// The first 20 by line and name.
    pub records: Vec<HighwayAccessPoint>,
}

/// One highway access point.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct HighwayAccessPoint {
    /// The highway.
    pub route_name: Option<String>,
    /// The access point.
    pub facility_name: Option<String>,
}

/// All that may be near a parcel.
#[derive(Debug)]
pub struct Surroundings {
    /// The facilities by kind, in the order an answer tells the kinds.
    kinds: Vec<Kind>,
    /// The highway access points by 시군구.
    access_points: BTreeMap<String, HighwayAccessPoints>,
    stores: Stores,
}

#[derive(Debug)]
struct Kind {
    kind: String,
    facilities: Vec<Facility>,
}

#[derive(Debug)]
struct Facility {
    /// Its key in its source.
    row_key: String,
    name: Option<String>,
    detail: Option<String>,
    at: Point,
    /// `at` on a sphere of radius one.
    on_sphere: [f64; 3],
}

/// How many stores stand at each point of the country, by bands of latitude.
#[derive(Debug)]
struct Stores(Vec<Band>);

#[derive(Debug)]
struct Band {
    /// The least and the greatest latitude of its points.
    south: f64,
    north: f64,
    /// From west to east.
    points: Vec<StorePoint>,
}

#[derive(Debug)]
struct StorePoint {
    lat: f64,
    lon: f64,
    stores: i64,
}

impl Table<3> for Surroundings {
    const OF: [Of; 3] = [
        (
            FACILITY,
            &[KEY, "kind", "row_key", "name", "detail", "lat", "lon"],
        ),
        (HIGHWAY_ACCESS, &[KEY, "route_name", "facility_name"]),
        (STORE, &[KEY, "lat", "lon", "stores"]),
    ];

    fn of([facilities, access_points, stores]: [Vec<RecordBatch>; 3]) -> anyhow::Result<Self> {
        Ok(Self {
            kinds: kinds_of(&facilities)?,
            access_points: by_sigungu(&access_points)?,
            stores: Stores::of(&stores)?,
        })
    }
}

fn kinds_of(facilities: &[RecordBatch]) -> anyhow::Result<Vec<Kind>> {
    let mut kinds: BTreeMap<String, Kind> = BTreeMap::new();
    for rows in facilities {
        let (keys, names_of_kinds) = (texts(rows, KEY)?, texts(rows, "kind")?);
        let row_keys = texts(rows, "row_key")?;
        let (names, details) = (texts(rows, "name")?, texts(rows, "detail")?);
        let [lat, lon] = degrees(rows)?;
        for row in 0..rows.num_rows() {
            let kind = kinds
                .entry(keys.value(row).to_owned())
                .or_insert_with(|| Kind {
                    kind: names_of_kinds.value(row).to_owned(),
                    facilities: Vec::new(),
                });
            let at = Point::new(lon.value(row), lat.value(row));
            kind.facilities.push(Facility {
                row_key: row_keys.value(row).to_owned(),
                name: text(names, row),
                detail: text(details, row),
                at,
                on_sphere: on_sphere(at),
            });
        }
    }
    Ok(kinds.into_values().collect())
}

fn by_sigungu(
    access_points: &[RecordBatch],
) -> anyhow::Result<BTreeMap<String, HighwayAccessPoints>> {
    let mut by_sigungu: BTreeMap<String, HighwayAccessPoints> = BTreeMap::new();
    for rows in access_points {
        let keys = texts(rows, KEY)?;
        let (routes, names) = (texts(rows, "route_name")?, texts(rows, "facility_name")?);
        for row in 0..rows.num_rows() {
            let points = by_sigungu.entry(keys.value(row).to_owned()).or_default();
            points.total += 1;
            if points.total <= RECORD_BOUND {
                points.records.push(HighwayAccessPoint {
                    route_name: text(routes, row),
                    facility_name: text(names, row),
                });
            }
        }
    }
    Ok(by_sigungu)
}

/// The text of a row, if it has one.
fn text(column: &StringArray, row: usize) -> Option<String> {
    column.is_valid(row).then(|| column.value(row).to_owned())
}

/// The latitudes and the longitudes of rows.
fn degrees(rows: &RecordBatch) -> anyhow::Result<[&Float64Array; 2]> {
    Ok([numbers(rows, "lat")?, numbers(rows, "lon")?])
}

fn on_sphere(at: Point) -> [f64; 3] {
    let (lon, lat) = (at.x().to_radians(), at.y().to_radians());
    [lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()]
}

/// The square of the straight line between two points of the sphere.
fn apart(one: [f64; 3], other: [f64; 3]) -> f64 {
    let axes = one.into_iter().zip(other);
    axes.map(|(one, other)| (one - other).powi(2)).sum()
}

impl Kind {
    /// The one nearest to `here`, exactly on the spheroid; an equal distance goes to the smaller `row_key`.
    ///
    /// The straight line through the sphere is within half a percent of the way on the spheroid, so the true nearest is
    /// always among those within two percent of the shortest line.
    fn nearest(&self, here: Point) -> Option<NearestFacility> {
        let centre = on_sphere(here);
        let lines = || {
            self.facilities
                .iter()
                .map(|facility| (apart(centre, facility.on_sphere), facility))
        };
        let shortest = lines().map(|(line, _)| line).fold(f64::INFINITY, f64::min);
        let limit = shortest.sqrt().mul_add(1.02, METRE).powi(2);
        let (metres, facility) = lines()
            .filter(|(line, _)| *line <= limit)
            .map(|(_, facility)| (Geodesic.distance(here, facility.at), facility))
            .min_by(|(near, one), (far, other)| {
                near.total_cmp(far)
                    .then_with(|| one.row_key.cmp(&other.row_key))
                    .then_with(|| (&one.name, &one.detail).cmp(&(&other.name, &other.detail)))
            })?;
        // A distance inside Korea is under a million metres.
        #[allow(clippy::cast_possible_truncation)]
        let distance_m = metres.round() as i64;
        Some(NearestFacility {
            kind: self.kind.clone(),
            name: facility.name.clone(),
            detail: facility.detail.clone(),
            distance_m,
        })
    }
}

impl Band {
    fn of(key: &str, mut points: Vec<StorePoint>) -> anyhow::Result<Self> {
        let ordered = points.is_sorted_by(|west, east| west.lon <= east.lon);
        ensure!(
            ordered,
            "the stores of band {key} do not lie from west to east"
        );
        points.shrink_to_fit();
        let latitudes = || points.iter().map(|point| point.lat);
        Ok(Self {
            south: latitudes().fold(f64::INFINITY, f64::min),
            north: latitudes().fold(f64::NEG_INFINITY, f64::max),
            points,
        })
    }
}

impl Stores {
    fn of(stores: &[RecordBatch]) -> anyhow::Result<Self> {
        let mut bands: Vec<(String, Vec<StorePoint>)> = Vec::new();
        for rows in stores {
            let (keys, [lat, lon]) = (texts(rows, KEY)?, degrees(rows)?);
            let stores: &Int64Array = numbers(rows, "stores")?;
            for row in 0..rows.num_rows() {
                let key = keys.value(row);
                if bands.last().is_none_or(|(last, _)| last != key) {
                    bands.push((key.to_owned(), Vec::new()));
                }
                if let Some((_, points)) = bands.last_mut() {
                    points.push(StorePoint {
                        lat: lat.value(row),
                        lon: lon.value(row),
                        stores: stores.value(row),
                    });
                }
            }
        }
        let bands = bands
            .into_iter()
            .map(|(key, points)| Band::of(&key, points));
        Ok(Self(bands.collect::<anyhow::Result<_>>()?))
    }

    /// How many lie within each of `reaches` (metres) of `here`.
    ///
    /// Over so short a reach the spheroid is flat to about a metre at three kilometres and a few centimetres at 500 m: what
    /// a degree is worth here is measured on it, and the points are told apart on that plane.
    fn within(&self, here: Point, reaches: &[u32]) -> Vec<StoresWithin> {
        const STEP: f64 = 0.001;
        let (lon, lat) = here.x_y();
        let north = Geodesic.distance(here, Point::new(lon, lat + STEP)) / STEP;
        let east = Geodesic.distance(here, Point::new(lon + STEP, lat)) / STEP;
        let farthest = f64::from(reaches.iter().copied().fold(0, u32::max));
        let (tall, wide) = (farthest / north, farthest / east);
        let mut counts: Vec<(f64, i64)> = reaches
            .iter()
            .map(|&reach| (f64::from(reach).powi(2), 0))
            .collect();
        let level = |band: &&Band| band.south <= lat + tall && band.north >= lat - tall;
        for Band { points, .. } in self.0.iter().filter(level) {
            let west = points.partition_point(|point| point.lon < lon - wide);
            let near = points[west..].iter();
            for point in near.take_while(|point| point.lon <= lon + wide) {
                let (up, along) = ((point.lat - lat) * north, (point.lon - lon) * east);
                let squared = up.mul_add(up, along * along);
                for (reach, count) in &mut counts {
                    if squared <= *reach {
                        *count += point.stores;
                    }
                }
            }
        }
        let counts = reaches.iter().zip(counts);
        counts
            .map(|(&reach_m, (_, count))| StoresWithin { reach_m, count })
            .collect()
    }
}

impl Surroundings {
    /// What is near the parcel `pnu` that stands at `here`, the stores within each of `reaches`.
    fn near(&self, pnu: &str, here: Option<Point>, reaches: &[u32]) -> Nearby {
        let (nearest, stores) = here.map_or_else(Default::default, |here| {
            let nearest = self.kinds.iter().filter_map(|kind| kind.nearest(here));
            (nearest.collect(), self.stores.within(here, reaches))
        });
        // The access points and a parcel's number of today both say the 시군구 by the code in force.
        let sigungu = pnu.get(..5).unwrap_or_default();
        Nearby {
            located: here.is_some(),
            nearest,
            stores,
            highway_access_points: self.access_points.get(sigungu).cloned().unwrap_or_default(),
        }
    }
}

/// What is near a parcel.
///
/// # Errors
/// A reach that is not one, or neither a number nor an id (400), no standing parcel has it (404), or the files cannot be
/// read now (503).
#[utoipa::path(
    get,
    path = "/v1/parcels/{asked}/nearby",
    security(()),
    params(
        ("asked" = String, Path, description = "The parcel's number (PNU, 19 digits), today's or an earlier one, or its id"),
        NearbyParams
    ),
    responses(
        (status = 200, description = "The nearest facilities, the stores around and the highway access points; `located` false when the parcel's point is not known yet", body = Nearby),
        (status = 400, description = "Neither a number nor an id, or `store_reach_m` is not a whole number from 1 to 3000"),
        (status = 404, description = "No standing parcel has it"),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn nearby(
    reading: Reading,
    Extension(named): Extension<Named>,
    Path(asked): Path<String>,
    Query(params): Query<NearbyParams>,
) -> Result<Response, Refusal> {
    let reaches = params
        .store_reach_m
        .as_deref()
        .map_or_else(|| Ok(STORE_REACHES_METRES.to_vec()), reach_of)?;
    let asked = Asked::read(&asked)?;
    let parcel = standing(&reading, &asked).await;
    let (pnu, here) = parcel
        .map_err(|error| Refusal::unread(&error))?
        .ok_or_else(no_such_parcel)?;
    let near = reading.open().surroundings.near(&pnu, here, &reaches);
    Ok(told(&reading, named, near))
}

/// The one reach asked for. Written one way only (no sign, no leading zero), as each spelling is an address of its own
/// to a cache.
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
