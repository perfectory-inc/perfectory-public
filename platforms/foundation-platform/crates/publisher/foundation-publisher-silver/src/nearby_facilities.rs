//! The rules of what is near a parcel, one place for the lane that writes the facilities' file
//! (`nearby_facilities_sync`) and the data API that answers from it (`GET /v1/places/{place_id}/nearby`).
//!
//! The nearest 공항, 철도역, 도시철도역, 초중등학교 and 대학 by the distance on the WGS84 spheroid, an equal distance to
//! the smaller `row_key` (owner 2026-11-12); the 상가(상권) stores within each of [`STORE_REACHES_METRES`] of the point; the
//! 고속도로 출입시설 of its 시군구.

use anyhow::ensure;

/// The 상가(상권) stores.
pub const STORE_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_COMMERCIAL_DISTRICT.table_name;
/// The 대학, placed on the parcel their address resolved to: the file gives no point.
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
/// The stores around a point are counted within each of these many metres of it, by distance, the nearest reach first:
/// the visitor picks one (owner 2026-12-26).
pub const STORE_REACHES_METRES: [u32; 3] = [500, 1000, 3000];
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

#[cfg(test)]
mod tests {
    use anyhow::Context;
    use serde_json::Value;

    use super::*;

    #[test]
    fn the_headers_are_the_file_contract_s() -> anyhow::Result<()> {
        let contract: Value = serde_json::from_str(include_str!(
            "../../../../datasets/sources/data-go-kr-file-data/data-go-kr-file-data.contract.json"
        ))?;
        let header = |table: &str| -> anyhow::Result<std::collections::BTreeSet<String>> {
            let file = &contract["files"][table.trim_start_matches("silver.")];
            let header = file
                .get("header")
                .or_else(|| file["member"].get("header"))
                .and_then(Value::as_array)
                .with_context(|| format!("no header for {table}"))?;
            Ok(header
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect())
        };
        for file in &POINT_FILES {
            let held = header(file.table)?;
            for name in [file.latitude, file.longitude]
                .into_iter()
                .chain(file.fields.iter().map(|(_, header)| *header))
            {
                assert!(held.contains(name), "{}: {name}", file.table);
            }
        }
        let university = header(UNIVERSITY_SOURCE.as_str())?;
        assert!(UNIVERSITY
            .1
            .iter()
            .all(|(_, name)| university.contains(*name)));
        let stores = header(STORE_SOURCE.as_str())?;
        assert!(stores.contains(STORE_COORDINATES.0) && stores.contains(STORE_COORDINATES.1));
        let highway = header(HIGHWAY_SOURCE.as_str())?;
        assert!(HIGHWAY_FIELDS
            .iter()
            .all(|(_, name)| highway.contains(*name)));
        Ok(())
    }
}
