//! `GET /v1/regions?parent=`: the 시도, a 시도's 시군구, a 시군구's 읍면동 or an 읍면동's 리, with their
//! names.
//!
//! The copy holds the index table's region names nationwide, less every code the code-current read
//! model (SSOT item 1, `silver.legal_dong_code_current`) says moved, and those moves: a parent asked
//! for by a renumbered code answers with the children of the code it became.

use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{places::with_copy, search::Refusal, AppState};

/// The query.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RegionParams {
    /// A 시도 (2 digits), 시군구 (5) or 읍면동 (8) code; none for the 시도.
    pub parent: Option<String>,
}

/// The children of a region.
#[derive(Debug, Serialize, ToSchema)]
pub struct RegionsResponse {
    /// The parent as asked for.
    pub parent: Option<String>,
    /// The code the parent was renumbered into, when it was (SSOT item 1).
    pub resolved_parent: Option<String>,
    /// By code.
    pub regions: Vec<Region>,
}

/// A region.
#[derive(Debug, Serialize, ToSchema)]
pub struct Region {
    /// The code as the `admin_code` filter takes it: 2, 5, 8 or 10 digits by level.
    pub code: String,
    /// The 10-digit legal-dong code.
    pub legal_dong_code: String,
    /// `sido`, `sigungu`, `legal_dong` or `ri`.
    pub level: String,
    /// The name.
    pub name: String,
    /// The name with the regions above it.
    pub full_name: String,
    /// Its centre.
    pub lat: Option<f64>,
    /// Its centre.
    pub lon: Option<f64>,
}

/// A level of the legal-dong codes: how long its codes are as a prefix, and the rows of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// 시도.
    Sido,
    /// 시군구.
    Sigungu,
    /// 읍면동.
    LegalDong,
    /// 리.
    Ri,
}

impl Level {
    /// The level whose prefix is `length` digits long.
    #[must_use]
    pub const fn of_prefix(length: usize) -> Option<Self> {
        match length {
            2 => Some(Self::Sido),
            5 => Some(Self::Sigungu),
            8 => Some(Self::LegalDong),
            10 => Some(Self::Ri),
            _ => None,
        }
    }

    /// The level below.
    #[must_use]
    pub const fn child(self) -> Option<Self> {
        match self {
            Self::Sido => Some(Self::Sigungu),
            Self::Sigungu => Some(Self::LegalDong),
            Self::LegalDong => Some(Self::Ri),
            Self::Ri => None,
        }
    }

    /// Its digits as a prefix.
    #[must_use]
    pub const fn prefix_length(self) -> usize {
        match self {
            Self::Sido => 2,
            Self::Sigungu => 5,
            Self::LegalDong => 8,
            Self::Ri => 10,
        }
    }

    /// Its name in the answer.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sido => "sido",
            Self::Sigungu => "sigungu",
            Self::LegalDong => "legal_dong",
            Self::Ri => "ri",
        }
    }

    /// The codes of this level, as SQL over `code`: the zeros after its prefix and a non-zero part.
    const fn rows(self) -> &'static str {
        match self {
            Self::Sido => "substr(code, 3) = '00000000'",
            Self::Sigungu => "substr(code, 6) = '00000' AND substr(code, 3, 3) <> '000'",
            Self::LegalDong => "substr(code, 9) = '00' AND substr(code, 6, 3) <> '000'",
            Self::Ri => "substr(code, 9) <> '00'",
        }
    }
}

/// The one 시군구 of a 시도 with no row of its own, as SQL over the region table's `r`: a single-tier city (세종) has a
/// 시군구 row alone, its name with nothing above it, and stands in the 시도 list too.
fn single_tier(table: &str) -> String {
    format!(
        "substr(r.code, 6) = '00000' AND substr(r.code, 3, 3) <> '000' AND r.full_name = r.name \
         AND NOT EXISTS (SELECT 1 FROM {table} s WHERE s.code = substr(r.code, 1, 2) || '00000000')"
    )
}

/// The 10-digit code of a prefix: zeros after it.
fn padded(prefix: &str) -> String {
    format!("{prefix:0<10}")
}

/// The regions under a parent.
///
/// # Errors
/// Not a 시도, 시군구 or 읍면동 code (400), no such region or one that split (404), or the copy did
/// not answer (503).
#[utoipa::path(
    get,
    path = "/v1/regions",
    security(()),
    params(RegionParams),
    responses(
        (status = 200, description = "The children of the parent, by code", body = RegionsResponse),
        (status = 400, description = "Not a 시도, 시군구 or 읍면동 code"),
        (status = 404, description = "No such region, or it split into several"),
        (status = 503, description = "The registry copy is missing or did not answer")
    )
)]
pub async fn regions(
    State(state): State<AppState>,
    Query(params): Query<RegionParams>,
) -> Result<Json<RegionsResponse>, Refusal> {
    let parent = params
        .parent
        .map(|parent| parent.trim().to_owned())
        .filter(|parent| !parent.is_empty());
    let level = match &parent {
        None => None,
        Some(code) => {
            let level = code
                .bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| Level::of_prefix(code.len()))
                .flatten()
                .filter(|level| level.child().is_some())
                .ok_or_else(|| {
                    Refusal(
                        StatusCode::BAD_REQUEST,
                        "parent must be a 시도 (2 digits), 시군구 (5) or 읍면동 (8) code"
                            .to_owned(),
                    )
                })?;
            Some(level)
        }
    };
    let asked = parent.clone();
    let answer = with_copy(&state, move |state, connection| {
        children(connection, state, asked.as_deref().zip(level))
    })
    .await?;
    let (resolved_parent, regions) = answer.ok_or_else(|| {
        Refusal(
            StatusCode::NOT_FOUND,
            "no such region, or it split into several".to_owned(),
        )
    })?;
    Ok(Json(RegionsResponse {
        parent,
        resolved_parent,
        regions,
    }))
}

/// The children of `parent` (its prefix and level; none: the 시도) and the code it was renumbered
/// into, if it was; none when the parent is not a region in force and moved nowhere single.
///
/// # Errors
/// The copy cannot be read.
pub fn children(
    connection: &duckdb::Connection,
    state: &AppState,
    parent: Option<(&str, Level)>,
) -> anyhow::Result<Option<(Option<String>, Vec<Region>)>> {
    let (prefix, child, resolved) = match parent {
        None => (String::new(), Level::Sido, None),
        Some((code, level)) => {
            let moved: Option<(Option<String>, String)> = connection
                .prepare(&format!(
                    "SELECT current_code, status FROM {} WHERE code = ?",
                    state.regions.moves_table
                ))?
                .query_map([padded(code)], |row| Ok((row.get(0)?, row.get(1)?)))?
                .next()
                .transpose()?;
            let (prefix, resolved) = match moved {
                None => (code.to_owned(), None),
                Some((Some(now), status)) if status == state.regions.current_status => {
                    let prefix: String = now.chars().take(level.prefix_length()).collect();
                    (prefix.clone(), Some(prefix))
                }
                Some(_) => return Ok(None),
            };
            let held: bool = connection.query_row(
                &format!(
                    "SELECT count(*) > 0 FROM {table} r WHERE r.code = ? \
                     OR (length(?) = 2 AND starts_with(r.code, ?) AND {single_tier})",
                    table = state.regions.table,
                    single_tier = single_tier(&state.regions.table),
                ),
                [&padded(&prefix), &prefix, &prefix],
                |row| row.get(0),
            )?;
            if !held {
                return Ok(None);
            }
            let Some(child) = level.child() else {
                return Ok(None);
            };
            (prefix, child, resolved)
        }
    };
    let of_level = if child == Level::Sido {
        format!(
            "(({}) OR ({}))",
            child.rows(),
            single_tier(&state.regions.table)
        )
    } else {
        child.rows().to_owned()
    };
    let mut statement = connection.prepare(&format!(
        "SELECT r.code, r.name, r.full_name, r.lat, r.lon FROM {} r \
         WHERE starts_with(r.code, ?) AND {of_level} ORDER BY r.code",
        state.regions.table,
    ))?;
    let regions = statement
        .query_map([&prefix], |row| {
            let legal_dong_code: String = row.get(0)?;
            Ok(Region {
                code: legal_dong_code
                    .chars()
                    .take(child.prefix_length())
                    .collect(),
                legal_dong_code,
                level: child.name().to_owned(),
                name: row.get(1)?,
                full_name: row.get(2)?,
                lat: row.get(3)?,
                lon: row.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some((resolved, regions)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_names_its_level_and_the_level_below() {
        assert_eq!(Level::of_prefix(2), Some(Level::Sido));
        assert_eq!(
            Level::of_prefix(5).and_then(Level::child),
            Some(Level::LegalDong)
        );
        assert_eq!(Level::of_prefix(8).and_then(Level::child), Some(Level::Ri));
        assert_eq!(Level::of_prefix(10).and_then(Level::child), None);
        assert_eq!(Level::of_prefix(3), None);
        assert_eq!(padded("99"), "9900000000");
        assert_eq!(padded("99999101"), "9999910100");
    }
}
