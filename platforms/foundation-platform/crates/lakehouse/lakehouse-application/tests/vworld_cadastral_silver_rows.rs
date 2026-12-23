//! Contract tests for `VWorld` cadastral Silver parcel-boundary row normalization.

use chrono::{DateTime, Utc};
use lakehouse_application::{
    normalize_vworld_cadastral_silver_parcel_boundary_rows, VWorldCadastralFeature,
    VWorldCadastralSilverParcelBoundaryRowsInput,
};
use serde_json::json;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const FIXTURE_VALID_FROM_UTC: &str = "2099-01-01T00:00:00Z";
const FIXTURE_INGESTED_AT_UTC: &str = "2099-01-01T00:00:01Z";

#[test]
fn normalizes_vworld_features_into_silver_parcel_boundary_rows() -> TestResult {
    let records = [VWorldCadastralFeature {
        pnu: "9999900801105800001".to_owned(),
        properties: json!({"jibun": "580-1", "bonbun": "0580", "bubun": "0001"}),
        geometry: json!({
            "type": "MultiPolygon",
            "coordinates": [[[
                [127.123_430, 36.123_440_0],
                [127.123_431, 36.123_440_0],
                [127.123_431, 36.123_441_0],
                [127.123_430, 36.123_441_0],
                [127.123_430, 36.123_440_0]
            ]]]
        }),
    }];
    let valid_from_utc = parse_utc(FIXTURE_VALID_FROM_UTC)?;
    let ingested_at_utc = parse_utc(FIXTURE_INGESTED_AT_UTC)?;

    let rows = normalize_vworld_cadastral_silver_parcel_boundary_rows(
        &VWorldCadastralSilverParcelBoundaryRowsInput {
            records: &records,
            source_record_id: "synthetic-source-record-0001",
            source_snapshot_id: "synthetic-source-snapshot-0001",
            valid_from_utc,
            ingested_at_utc,
        },
    )?;

    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(
        row.boundary_id,
        "vworld-cadastral:parcel-boundary:pnu:9999900801105800001"
    );
    assert_eq!(row.pnu, "9999900801105800001");
    assert_eq!(row.sido_code, "99");
    assert_eq!(row.sigungu_code, "99999");
    assert_eq!(row.bjdong_code, "9999900801");
    assert_eq!(row.jibun.as_deref(), Some("580-1"));
    assert_eq!(row.bonbun.as_deref(), Some("0580"));
    assert_eq!(row.bubun.as_deref(), Some("0001"));
    assert_eq!(row.geometry_srid, 4326);
    assert_close(row.bbox.min_x, 127.123_430);
    assert_close(row.bbox.min_y, 36.123_440_0);
    assert_close(row.bbox.max_x, 127.123_431);
    assert_close(row.bbox.max_y, 36.123_441_0);
    assert!(row
        .geometry_wkb
        .starts_with(&[1, 6, 0, 0, 0, 1, 0, 0, 0, 1, 3, 0, 0, 0]));
    assert_eq!(row.geometry_checksum_sha256.len(), 64);
    assert!(row
        .geometry_checksum_sha256
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
    assert_eq!(row.source_record_id, "synthetic-source-record-0001");
    assert_eq!(row.source_snapshot_id, "synthetic-source-snapshot-0001");
    assert_eq!(row.valid_from_utc, valid_from_utc);
    assert_eq!(row.ingested_at_utc, ingested_at_utc);
    Ok(())
}

#[test]
fn silver_parcel_boundary_normalization_rejects_non_polygon_geometry() -> TestResult {
    let records = [VWorldCadastralFeature {
        pnu: "9999900801105800001".to_owned(),
        properties: json!({}),
        geometry: json!({"type": "Point", "coordinates": [127.123_430, 36.123_440]}),
    }];

    let error = normalize_vworld_cadastral_silver_parcel_boundary_rows(
        &VWorldCadastralSilverParcelBoundaryRowsInput {
            records: &records,
            source_record_id: "synthetic-source-record-0001",
            source_snapshot_id: "synthetic-source-snapshot-0001",
            valid_from_utc: parse_utc(FIXTURE_VALID_FROM_UTC)?,
            ingested_at_utc: parse_utc(FIXTURE_INGESTED_AT_UTC)?,
        },
    )
    .err()
    .ok_or("non-polygon cadastral geometry must be rejected")?;

    assert!(
        error
            .to_string()
            .contains("unsupported geometry type Point"),
        "unexpected error: {error}"
    );
    Ok(())
}

fn parse_utc(raw: &str) -> Result<DateTime<Utc>, chrono::ParseError> {
    Ok(DateTime::parse_from_rfc3339(raw)?.with_timezone(&Utc))
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 0.000_000_001,
        "expected {actual} to be close to {expected}"
    );
}
