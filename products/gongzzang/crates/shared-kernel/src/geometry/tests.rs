#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::*;

// ── Valid construction ────────────────────────────────────────

#[test]
fn wgs84_repository_synthetic_point() {
    // Repository-reserved synthetic WGS84 point.
    let p = PointSrid::try_new_wgs84(127.123_470_234_54, 36.123_456_6).expect("valid WGS84");
    assert!((p.lng - 127.123_470_234_54).abs() < f64::EPSILON);
    assert!((p.lat - 36.123_456_6).abs() < f64::EPSILON);
    assert_eq!(p.srid, Srid::Wgs84);
}

#[test]
fn wgs84_origin_zero_zero() {
    let p = PointSrid::try_new_wgs84(0.0, 0.0).expect("origin valid");
    assert!(p.lng.abs() < f64::EPSILON);
    assert!(p.lat.abs() < f64::EPSILON);
}

#[test]
fn wgs84_boundary_lng_180() {
    let p = PointSrid::try_new_wgs84(180.0, 0.0).expect("boundary 180 inclusive");
    assert!((p.lng - 180.0).abs() < f64::EPSILON);
}

#[test]
fn wgs84_boundary_lng_neg_180() {
    let p = PointSrid::try_new_wgs84(-180.0, 0.0).expect("boundary -180 inclusive");
    assert!((p.lng + 180.0).abs() < f64::EPSILON);
}

#[test]
fn wgs84_boundary_lat_90() {
    let p = PointSrid::try_new_wgs84(0.0, 90.0).expect("boundary 90 inclusive");
    assert!((p.lat - 90.0).abs() < f64::EPSILON);
}

#[test]
fn wgs84_boundary_lat_neg_90() {
    let p = PointSrid::try_new_wgs84(0.0, -90.0).expect("boundary -90 inclusive");
    assert!((p.lat + 90.0).abs() < f64::EPSILON);
}

// ── Range rejection ─────────────────────────────────────────────

#[test]
fn rejects_lng_above_180() {
    let err = PointSrid::try_new_wgs84(180.5, 0.0).unwrap_err();
    assert!(matches!(err, GeometryError::LngOutOfRange { actual } if actual > 180.0));
}

#[test]
fn rejects_lng_below_neg_180() {
    let err = PointSrid::try_new_wgs84(-181.0, 0.0).unwrap_err();
    assert!(matches!(err, GeometryError::LngOutOfRange { .. }));
}

#[test]
fn rejects_lat_above_90() {
    let err = PointSrid::try_new_wgs84(0.0, 91.0).unwrap_err();
    assert!(matches!(err, GeometryError::LatOutOfRange { .. }));
}

#[test]
fn rejects_lat_below_neg_90() {
    let err = PointSrid::try_new_wgs84(0.0, -91.0).unwrap_err();
    assert!(matches!(err, GeometryError::LatOutOfRange { .. }));
}

// ── Not finite rejection ────────────────────────────────────────

#[test]
fn rejects_lng_nan() {
    let err = PointSrid::try_new_wgs84(f64::NAN, 0.0).unwrap_err();
    assert!(matches!(err, GeometryError::NotFinite { .. }));
}

#[test]
fn rejects_lat_nan() {
    let err = PointSrid::try_new_wgs84(0.0, f64::NAN).unwrap_err();
    assert!(matches!(err, GeometryError::NotFinite { .. }));
}

#[test]
fn rejects_lng_infinity() {
    let err = PointSrid::try_new_wgs84(f64::INFINITY, 0.0).unwrap_err();
    assert!(matches!(err, GeometryError::NotFinite { .. }));
}

#[test]
fn rejects_lng_neg_infinity() {
    let err = PointSrid::try_new_wgs84(f64::NEG_INFINITY, 0.0).unwrap_err();
    assert!(matches!(err, GeometryError::NotFinite { .. }));
}

#[test]
fn copy_semantics_preserves_srid() {
    let p = PointSrid::try_new_wgs84(0.0, 0.0).expect("ok");
    let q = p; // Copy
    assert_eq!(p.srid, q.srid);
    assert!((p.lng - q.lng).abs() < f64::EPSILON);
}
