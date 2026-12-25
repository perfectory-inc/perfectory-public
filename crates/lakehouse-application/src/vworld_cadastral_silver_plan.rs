//! Silver normalization helpers for `VWorld` cadastral parcel-boundary rows.

use chrono::{DateTime, Utc};
use foundation_shared_kernel::{Pnu, Sha256Hex};
use serde_json::Value as JsonValue;
use thiserror::Error;

use crate::polygonal_geometry::{
    geometry_bounding_box, geometry_to_wkb, GeoPoint, GeometryBoundingBox, LinearRing,
    ParsedPolygonalGeometry, PolygonRings, PolygonalGeometryError,
};
use crate::silver_quality::validate_lineage_part;

const GEOMETRY_SRID: i32 = 4326;

/// One `VWorld` cadastral feature.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VWorldCadastralFeature {
    /// Nineteen-digit parcel number.
    pub pnu: String,
    /// The provider's attributes (`jibun`, `bonbun`, `bubun`).
    pub properties: JsonValue,
    /// The `GeoJSON` geometry, `EPSG:4326`.
    pub geometry: JsonValue,
}

/// Input required to normalize `VWorld` cadastral features into Silver rows.
pub struct VWorldCadastralSilverParcelBoundaryRowsInput<'a> {
    /// The features to normalize, in the order the rows come out.
    pub records: &'a [VWorldCadastralFeature],
    /// Source-record lineage id for this normalization batch.
    pub source_record_id: &'a str,
    /// Source-snapshot lineage id for this normalization batch.
    pub source_snapshot_id: &'a str,
    /// UTC timestamp from which these parcel boundaries are valid.
    pub valid_from_utc: DateTime<Utc>,
    /// UTC timestamp when the rows were ingested into the foundation-platform lakehouse flow.
    pub ingested_at_utc: DateTime<Utc>,
}

/// Silver `silver.parcel_boundary` row prepared from one `VWorld` cadastral feature.
#[derive(Clone, Debug, PartialEq)]
pub struct VWorldCadastralSilverParcelBoundaryRow {
    /// Stable parcel-boundary identity.
    pub boundary_id: String,
    /// Canonical 19-digit parcel number.
    pub pnu: String,
    /// Two-digit province/city code derived from PNU.
    pub sido_code: String,
    /// Five-digit city/county/district code derived from PNU.
    pub sigungu_code: String,
    /// Ten-digit legal-dong code derived from PNU.
    pub bjdong_code: String,
    /// Provider parcel lot label.
    pub jibun: Option<String>,
    /// Provider main lot number.
    pub bonbun: Option<String>,
    /// Provider sub lot number.
    pub bubun: Option<String>,
    /// Standard little-endian WKB geometry bytes for `GeoParquet` writers.
    pub geometry_wkb: Vec<u8>,
    /// Spatial reference id for the geometry.
    pub geometry_srid: i32,
    /// Bounding box derived from the full polygon geometry.
    pub bbox: GeometryBoundingBox,
    /// Lowercase SHA-256 checksum of `geometry_wkb`.
    pub geometry_checksum_sha256: String,
    /// Source-record lineage id.
    pub source_record_id: String,
    /// Source-snapshot lineage id.
    pub source_snapshot_id: String,
    /// UTC timestamp from which the row is valid.
    pub valid_from_utc: DateTime<Utc>,
    /// UTC timestamp until which the row is valid.
    pub valid_to_utc: Option<DateTime<Utc>>,
    /// UTC timestamp when the row entered the lakehouse flow.
    pub ingested_at_utc: DateTime<Utc>,
}

/// Error returned while normalizing `VWorld` cadastral features into Silver rows.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum VWorldCadastralSilverPlanError {
    /// Input data cannot be represented as a Silver parcel-boundary row.
    #[error("invalid VWorld cadastral Silver parcel-boundary input: {0}")]
    InvalidInput(String),
}

impl From<PolygonalGeometryError> for VWorldCadastralSilverPlanError {
    fn from(error: PolygonalGeometryError) -> Self {
        Self::InvalidInput(error.to_string())
    }
}

/// Normalizes `VWorld` cadastral features into Silver parcel-boundary rows.
///
/// The returned rows are ordered by the input records. Geometry is converted from `GeoJSON`
/// `Polygon` or `MultiPolygon` into standard little-endian WKB so the downstream `GeoParquet`
/// writer does not need to guess provider-specific geometry semantics.
///
/// # Errors
///
/// Returns `VWorldCadastralSilverPlanError` when lineage fields are empty, PNU validation fails,
/// provider properties have unexpected types, or the geometry is not a valid polygonal `GeoJSON`
/// object.
pub fn normalize_vworld_cadastral_silver_parcel_boundary_rows(
    input: &VWorldCadastralSilverParcelBoundaryRowsInput<'_>,
) -> Result<Vec<VWorldCadastralSilverParcelBoundaryRow>, VWorldCadastralSilverPlanError> {
    validate_lineage_part("source_record_id", input.source_record_id)
        .map_err(VWorldCadastralSilverPlanError::InvalidInput)?;
    validate_lineage_part("source_snapshot_id", input.source_snapshot_id)
        .map_err(VWorldCadastralSilverPlanError::InvalidInput)?;

    input
        .records
        .iter()
        .map(|record| normalize_record(record, input))
        .collect()
}

fn normalize_record(
    record: &VWorldCadastralFeature,
    input: &VWorldCadastralSilverParcelBoundaryRowsInput<'_>,
) -> Result<VWorldCadastralSilverParcelBoundaryRow, VWorldCadastralSilverPlanError> {
    let pnu = Pnu::parse(record.pnu.clone()).map_err(|error| {
        VWorldCadastralSilverPlanError::InvalidInput(format!("invalid pnu {}: {error}", record.pnu))
    })?;
    let parsed_geometry = parse_geojson_polygonal_geometry(&record.geometry, pnu.as_str())?;
    let bbox = geometry_bounding_box(&parsed_geometry)?;
    let geometry_wkb = geometry_to_wkb(&parsed_geometry)?;
    let geometry_checksum_sha256 = String::from(Sha256Hex::of(&geometry_wkb));

    Ok(VWorldCadastralSilverParcelBoundaryRow {
        boundary_id: format!("vworld-cadastral:parcel-boundary:pnu:{}", pnu.as_str()),
        pnu: pnu.as_str().to_owned(),
        sido_code: pnu.sido_code().to_owned(),
        sigungu_code: pnu.sigungu_code().to_owned(),
        bjdong_code: pnu.bjdong_code().to_owned(),
        jibun: optional_property_string(&record.properties, "jibun", pnu.as_str())?,
        bonbun: optional_property_string(&record.properties, "bonbun", pnu.as_str())?,
        bubun: optional_property_string(&record.properties, "bubun", pnu.as_str())?,
        geometry_wkb,
        geometry_srid: GEOMETRY_SRID,
        bbox,
        geometry_checksum_sha256,
        source_record_id: input.source_record_id.to_owned(),
        source_snapshot_id: input.source_snapshot_id.to_owned(),
        valid_from_utc: input.valid_from_utc,
        valid_to_utc: None,
        ingested_at_utc: input.ingested_at_utc,
    })
}

fn optional_property_string(
    properties: &JsonValue,
    field: &'static str,
    pnu: &str,
) -> Result<Option<String>, VWorldCadastralSilverPlanError> {
    match properties.get(field) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(VWorldCadastralSilverPlanError::InvalidInput(format!(
            "property {field} for pnu {pnu} must be a string when present"
        ))),
    }
}

/// Parses an `EPSG:4326` `GeoJSON` `Polygon` or `MultiPolygon` into rings; `pnu` only labels an error
/// (the 용도지역지구 areas pass their layer and area id).
///
/// # Errors
/// Returns `VWorldCadastralSilverPlanError` when the geometry is not a closed polygonal one.
pub fn parse_geojson_polygonal_geometry(
    geometry: &JsonValue,
    pnu: &str,
) -> Result<ParsedPolygonalGeometry, VWorldCadastralSilverPlanError> {
    let geometry_type = geometry
        .get("type")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| invalid_geometry(pnu, "geometry.type must be a string"))?;
    let coordinates = geometry
        .get("coordinates")
        .ok_or_else(|| invalid_geometry(pnu, "geometry.coordinates is required"))?;

    match geometry_type {
        "Polygon" => Ok(ParsedPolygonalGeometry::Polygon(parse_polygon(
            coordinates,
            pnu,
        )?)),
        "MultiPolygon" => {
            let polygons = coordinates.as_array().ok_or_else(|| {
                invalid_geometry(pnu, "MultiPolygon coordinates must be an array")
            })?;
            if polygons.is_empty() {
                return Err(invalid_geometry(
                    pnu,
                    "MultiPolygon coordinates must contain at least one polygon",
                ));
            }
            polygons
                .iter()
                .map(|polygon| parse_polygon(polygon, pnu))
                .collect::<Result<Vec<_>, _>>()
                .map(ParsedPolygonalGeometry::MultiPolygon)
        }
        unsupported => Err(VWorldCadastralSilverPlanError::InvalidInput(format!(
            "unsupported geometry type {unsupported} for pnu {pnu}"
        ))),
    }
}

fn parse_polygon(
    coordinates: &JsonValue,
    pnu: &str,
) -> Result<PolygonRings, VWorldCadastralSilverPlanError> {
    let rings = coordinates
        .as_array()
        .ok_or_else(|| invalid_geometry(pnu, "Polygon coordinates must be an array of rings"))?;
    if rings.is_empty() {
        return Err(invalid_geometry(
            pnu,
            "Polygon coordinates must contain at least one ring",
        ));
    }
    rings
        .iter()
        .map(|ring| parse_linear_ring(ring, pnu))
        .collect()
}

fn parse_linear_ring(
    coordinates: &JsonValue,
    pnu: &str,
) -> Result<LinearRing, VWorldCadastralSilverPlanError> {
    let positions = coordinates
        .as_array()
        .ok_or_else(|| invalid_geometry(pnu, "linear ring must be an array of positions"))?;
    if positions.len() < 4 {
        return Err(invalid_geometry(
            pnu,
            "linear ring must contain at least four positions",
        ));
    }
    let ring = positions
        .iter()
        .map(|position| parse_position(position, pnu))
        .collect::<Result<Vec<_>, _>>()?;

    if ring.first() != ring.last() {
        return Err(invalid_geometry(pnu, "linear ring must be closed"));
    }
    Ok(ring)
}

fn parse_position(
    position: &JsonValue,
    pnu: &str,
) -> Result<GeoPoint, VWorldCadastralSilverPlanError> {
    let values = position
        .as_array()
        .ok_or_else(|| invalid_geometry(pnu, "position must be an array"))?;
    if values.len() < 2 {
        return Err(invalid_geometry(
            pnu,
            "position must contain at least x and y coordinates",
        ));
    }
    let x = coordinate_number(&values[0], "x", pnu)?;
    let y = coordinate_number(&values[1], "y", pnu)?;
    Ok(GeoPoint { x, y })
}

fn coordinate_number(
    value: &JsonValue,
    label: &'static str,
    pnu: &str,
) -> Result<f64, VWorldCadastralSilverPlanError> {
    let coordinate = value.as_f64().ok_or_else(|| {
        let reason = format!("coordinate {label} must be a number");
        invalid_geometry(pnu, &reason)
    })?;
    if coordinate.is_finite() {
        return Ok(coordinate);
    }
    let reason = format!("coordinate {label} must be finite");
    Err(invalid_geometry(pnu, &reason))
}

fn invalid_geometry(pnu: &str, reason: &str) -> VWorldCadastralSilverPlanError {
    VWorldCadastralSilverPlanError::InvalidInput(format!(
        "invalid GeoJSON geometry for pnu {pnu}: {reason}"
    ))
}
