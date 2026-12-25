//! The rules of what is near a parcel, one place for the lane that writes the facilities' file
//! (`nearby_facilities_sync`) and the data API that answers from it (`GET /v1/places/{place_id}/nearby`).
//!
//! The nearest 공항, 철도역, 도시철도역, 초중등학교 and 대학 by the distance on the WGS84 spheroid, an equal distance to
//! the smaller `row_key` (owner 2026-11-12); the 상가(상권) stores in the H3 cells within [`STORE_H3_RING`] rings of
//! the parcel's cell; the 고속도로 출입시설 of its 시군구.

use anyhow::{ensure, Context as _};

/// The 상가(상권) stores.
pub const STORE_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_COMMERCIAL_DISTRICT.table_name;
/// The 대학, placed at the centroid of the parcel their address resolved to.
pub const UNIVERSITY_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_UNIVERSITY.table_name;
/// The 고속도로 출입시설, placed by the 법정동 code their names resolved to.
pub const HIGHWAY_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_HIGHWAY_ACCESS_POINT.table_name;
/// A point file: its table, the document key, its latitude and longitude headers, and its
/// `(document field, header)` pairs, as `data-go-kr-file-data.contract.json` names the headers.
pub struct PointFile {
    /// The Silver table.
    pub table: &'static str,
    /// The document key.
    pub key: &'static str,
    /// The latitude header.
    pub latitude: &'static str,
    /// The longitude header.
    pub longitude: &'static str,
    /// The document fields and the headers they are read from, in the document's order.
    pub fields: &'static [(&'static str, &'static str)],
}

/// The files whose rows carry coordinates, in the document's order.
pub const POINT_FILES: [PointFile; 4] = [
    PointFile {
        table: "silver.airport",
        key: "airport",
        latitude: "위도(WGS84좌표)",
        longitude: "경도(WGS84좌표)",
        fields: &[("name", "공항명")],
    },
    PointFile {
        table: "silver.railway_station",
        key: "railway_station",
        latitude: "위도좌표",
        longitude: "경도좌표",
        fields: &[("name", "역이름")],
    },
    PointFile {
        table: "silver.subway_station",
        key: "subway_station",
        latitude: "LATITUDE",
        longitude: "LONGITUDE",
        fields: &[("name", "STATN_NM"), ("route_name", "ROUTE_NM")],
    },
    PointFile {
        table: "silver.school_location",
        key: "school",
        latitude: "LATITUDE",
        longitude: "LONGITUDE",
        fields: &[("name", "SCHOOL_NM"), ("school_level", "SCHOOL_SE")],
    },
];
/// The 대학's document key and fields.
pub const UNIVERSITY: (&str, &[(&str, &str)]) = (
    "university",
    &[("name", "SCHL_NM"), ("school_kind", "SCHL_SE_NM")],
);
/// The highway list's fields.
pub const HIGHWAY_FIELDS: [(&str, &str); 2] =
    [("route_name", "노선명"), ("facility_name", "출입시설")];
/// The stores' coordinate headers.
pub const STORE_COORDINATES: (&str, &str) = ("위도", "경도");
/// The H3 resolution the stores are counted at.
///
/// Resolution 9 cells average 0.105 km² (edge about 174 m, h3geo.org); the parcel's cell and the
/// two rings around it are 19 cells, about 2.0 km², as much as a circle of about 800 m radius,
/// centred on the parcel's cell (not on the parcel).
pub const STORE_H3_RESOLUTION: u8 = 9;
/// The rings around a parcel's cell whose stores it counts.
pub const STORE_H3_RING: u8 = 2;
/// At most this many highway access points are listed (the total is always given).
pub const RECORD_BOUND: u32 = 20;
/// The mainland, Jeju, Ulleung and Dokdo, with margin (degrees): a coordinate outside it, or not a
/// number, is the source's error and not a candidate.
pub const KOREA_LATITUDE: (f64, f64) = (32.5, 39.0); // public-repository-safety: reviewed-runtime-coordinate
/// See [`KOREA_LATITUDE`].
pub const KOREA_LONGITUDE: (f64, f64) = (124.0, 132.0); // public-repository-safety: reviewed-runtime-coordinate

/// A header as a JSON path into `provider_fields_json`.
///
/// # Errors
/// Returns an error when the header holds a quote.
pub fn field(header: &str) -> anyhow::Result<String> {
    ensure!(
        !header.contains(['\'', '"', '\\']),
        "a header holds a quote: {header}"
    );
    Ok(format!(
        "json_extract_string(provider_fields_json, '$.\"{header}\"')"
    ))
}

/// Whether a point lies in Korea ([`KOREA_LATITUDE`], [`KOREA_LONGITUDE`]), as a predicate.
#[must_use]
pub fn inside(latitude: &str, longitude: &str) -> String {
    format!(
        "{latitude} BETWEEN {} AND {} AND {longitude} BETWEEN {} AND {}",
        KOREA_LATITUDE.0, KOREA_LATITUDE.1, KOREA_LONGITUDE.0, KOREA_LONGITUDE.1
    )
}

/// The H3 cell (resolution [`STORE_H3_RESOLUTION`]) of a point, as Sedona's `ST_H3CellIDs` and the
/// h3 library give it (H3 v4).
///
/// H3 is computed in the publisher with h3o (a Rust implementation of the H3 library): `DuckDB`'s
/// community h3 extension loads only with unsigned extensions allowed, which the release refuses.
fn cell(lat: f64, lon: f64) -> anyhow::Result<h3o::CellIndex> {
    let resolution = h3o::Resolution::try_from(STORE_H3_RESOLUTION)?;
    Ok(h3o::LatLng::new(lat, lon)
        .with_context(|| format!("({lat}, {lon}) is no point"))?
        .to_cell(resolution))
}

/// The store cell ([`STORE_H3_RESOLUTION`]) of a point.
///
/// # Errors
/// Returns an error when the point is not a coordinate.
pub fn store_cell(lat: f64, lon: f64) -> anyhow::Result<u64> {
    Ok(u64::from(cell(lat, lon)?))
}

/// The cells whose stores are counted for the point: its own and those within [`STORE_H3_RING`] rings of it.
///
/// # Errors
/// Returns an error when the point is not a coordinate.
pub fn store_cells_around(lat: f64, lon: f64) -> anyhow::Result<Vec<u64>> {
    Ok(cell(lat, lon)?
        .grid_disk::<Vec<_>>(u32::from(STORE_H3_RING))
        .into_iter()
        .map(u64::from)
        .collect())
}
