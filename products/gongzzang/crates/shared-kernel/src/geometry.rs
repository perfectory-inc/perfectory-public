//! 공간 좌표 (`PointSrid`) 값 객체.
//!
//! `WGS84` (`EPSG:4326`) `Point`만 V1에서 지원해요. `Srid`를 항상 동반하므로
//! `PostGIS` 쿼리에서 좌표계 누락이 컴파일 타임에 막혀요.
//!
//! `lat` ∈ `[-90, 90]`, `lng` ∈ `[-180, 180]` 범위 검증해요. `NaN`/`±∞` 거부.
//! Parcel-attached listing marker placement is resolved from PNU anchors outside this value object.

use crate::srid::Srid;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 좌표계 명시 `Point` 값 객체.
///
/// 모든 필드 `pub` — `Geometry`는 가벼운 좌표 묶음이라 캡슐화 비용이 정당화 안 돼요.
/// 무효 상태는 `try_new_*`에서 거부되므로 직접 구성도 안전해요.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PointSrid {
    /// 경도 (longitude).
    pub lng: f64,
    /// 위도 (latitude).
    pub lat: f64,
    /// 좌표계.
    pub srid: Srid,
}

/// `PointSrid` 검증 에러.
#[derive(Debug, Error)]
pub enum GeometryError {
    /// 경도가 `[-180, 180]` 범위 밖.
    #[error("longitude out of [-180, 180]: {actual}")]
    LngOutOfRange {
        /// 입력 경도.
        actual: f64,
    },
    /// 위도가 `[-90, 90]` 범위 밖.
    #[error("latitude out of [-90, 90]: {actual}")]
    LatOutOfRange {
        /// 입력 위도.
        actual: f64,
    },
    /// 좌표가 `NaN` 또는 `±∞`.
    #[error("coordinate must be finite (got lng={lng}, lat={lat})")]
    NotFinite {
        /// 입력 경도.
        lng: f64,
        /// 입력 위도.
        lat: f64,
    },
}

impl PointSrid {
    /// `WGS84` `Point` 생성. `lng/lat` 범위 검증.
    ///
    /// # Errors
    ///
    /// `NaN`/`±∞` → `NotFinite`. `lng ∉ [-180, 180]` → `LngOutOfRange`.
    /// `lat ∉ [-90, 90]` → `LatOutOfRange`.
    pub fn try_new_wgs84(lng: f64, lat: f64) -> Result<Self, GeometryError> {
        if !lng.is_finite() || !lat.is_finite() {
            return Err(GeometryError::NotFinite { lng, lat });
        }
        if !(-180.0..=180.0).contains(&lng) {
            return Err(GeometryError::LngOutOfRange { actual: lng });
        }
        if !(-90.0..=90.0).contains(&lat) {
            return Err(GeometryError::LatOutOfRange { actual: lat });
        }
        Ok(Self {
            lng,
            lat,
            srid: Srid::Wgs84,
        })
    }
}

#[cfg(test)]
mod tests;
