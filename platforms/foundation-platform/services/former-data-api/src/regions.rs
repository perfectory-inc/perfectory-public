//! `GET /v1/regions?parent=`: the 시도, a 시도's 시군구, a 시군구's 읍면동 or an 읍면동's 리, with their
//! names. `GET /v1/regions:lookup?codes=`: the regions many codes stand for today.
//!
//! The copy holds the index table's region names nationwide, less every code the code-current read
//! model (SSOT item 1, `silver.legal_dong_code_current`) says moved, and those moves: a parent asked
//! for by a renumbered code answers with the children of the code it became.

use std::collections::HashMap;

use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{
    places::{registered_codes, with_copy},
    refusal::Refusal,
    AppState,
};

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
    /// Its centre; of a 시도 or a 시군구, that of the 읍면동 nearest its middle.
    pub lat: Option<f64>,
    /// Longitude of the same point.
    pub lon: Option<f64>,
}

/// The query of a lookup.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RegionLookupParams {
    /// 10-digit legal-dong codes separated by commas, at most 200; a PNU starts with its own.
    pub codes: String,
}

/// The regions asked for by code.
#[derive(Debug, Serialize, ToSchema)]
pub struct RegionLookupResponse {
    /// One for each code asked for, in the order first asked.
    pub found: Vec<FoundRegion>,
}

/// What one code stands for today.
#[derive(Debug, Serialize, ToSchema)]
pub struct FoundRegion {
    /// The code as asked for.
    pub asked: String,
    /// The region in force: the one the code was renumbered into, when it was. None when no region
    /// has the code or it split into several.
    pub region: Option<Region>,
    /// The one code that became the region's when the region was renumbered whole. None when it never was, or when
    /// several codes became it.
    pub former_code: Option<String>,
    /// The codes the place registry has the parcels of `asked` under, when those are others and the region changed its
    /// code whole: a PNU under `asked` no place ever had names the parcel with the same other nine digits under these,
    /// and none when two parcels have them.
    pub registered_codes: Vec<String>,
}

/// How many codes one lookup takes.
const LOOKUP_CODES: usize = 200;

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

    /// The level a 10-digit code is of: the zeros it ends in.
    #[must_use]
    pub fn of_code(code: &str) -> Self {
        if code.ends_with("00000000") {
            Self::Sido
        } else if code.ends_with("00000") {
            Self::Sigungu
        } else if code.ends_with("00") {
            Self::LegalDong
        } else {
            Self::Ri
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
        .query_map([&prefix], |row| region(row, child))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some((resolved, regions)))
}

/// The region of `level` in a row of (code, name, full name, lat, lon).
fn region(row: &duckdb::Row<'_>, level: Level) -> duckdb::Result<Region> {
    let legal_dong_code: String = row.get(0)?;
    Ok(Region {
        code: legal_dong_code
            .chars()
            .take(level.prefix_length())
            .collect(),
        legal_dong_code,
        level: level.name().to_owned(),
        name: row.get(1)?,
        full_name: row.get(2)?,
        lat: row.get(3)?,
        lon: row.get(4)?,
    })
}

/// The regions many codes stand for today.
///
/// # Errors
/// No code, too many, or one that is not 10 digits (400), or the copy did not answer (503).
#[utoipa::path(
    get,
    path = "/v1/regions:lookup",
    security(()),
    params(RegionLookupParams),
    responses(
        (status = 200, description = "The region in force each code stands for, if one does", body = RegionLookupResponse),
        (status = 400, description = "Not 1 to 200 legal-dong codes of 10 digits separated by commas"),
        (status = 503, description = "The registry copy is missing or did not answer")
    )
)]
pub async fn region_lookup(
    State(state): State<AppState>,
    Query(params): Query<RegionLookupParams>,
) -> Result<Json<RegionLookupResponse>, Refusal> {
    let mut codes: Vec<String> = Vec::new();
    for code in params.codes.split(',') {
        if !codes.iter().any(|seen| seen == code) {
            codes.push(code.to_owned());
        }
    }
    let legal_dong = |code: &String| code.len() == 10 && code.bytes().all(|b| b.is_ascii_digit());
    if codes.len() > LOOKUP_CODES || !codes.iter().all(legal_dong) {
        return Err(Refusal(
            StatusCode::BAD_REQUEST,
            format!("codes must be 1 to {LOOKUP_CODES} legal-dong codes of 10 digits, separated by commas"),
        ));
    }
    let found = with_copy(&state, move |state, connection| {
        in_force(connection, state, codes)
    })
    .await?;
    Ok(Json(RegionLookupResponse { found }))
}

/// The region in force each of `codes` stands for.
///
/// # Errors
/// The copy cannot be read.
pub fn in_force(
    connection: &duckdb::Connection,
    state: &AppState,
    codes: Vec<String>,
) -> anyhow::Result<Vec<FoundRegion>> {
    // One statement for them all: asked one by one, 200 codes took the request's whole time limit.
    let mut found: HashMap<String, (Region, Option<String>)> = connection
        .prepare(&format!(
            "WITH asked AS (SELECT unnest(string_split($1, ',')) AS code), \
                  today AS (SELECT a.code AS asked, CASE WHEN m.code IS NULL THEN a.code \
                              WHEN m.status = $2 THEN coalesce(m.current_code, a.code) END AS code \
                            FROM asked a LEFT JOIN {moves} m ON m.code = a.code), \
                  former AS (SELECT current_code, min(code) AS code FROM {moves} WHERE status = $2 \
                             GROUP BY current_code HAVING count(*) = 1) \
             SELECT r.code, r.name, r.full_name, r.lat, r.lon, former.code, today.asked \
             FROM today JOIN {regions} r ON r.code = today.code \
             LEFT JOIN former ON former.current_code = r.code",
            regions = state.regions.table,
            moves = state.regions.moves_table,
        ))?
        .query_map([&codes.join(","), &state.regions.current_status], |row| {
            let code: String = row.get(0)?;
            Ok((
                row.get(6)?,
                (region(row, Level::of_code(&code))?, row.get(5)?),
            ))
        })?
        .collect::<Result<_, _>>()?;
    let asked: Vec<&str> = codes.iter().map(String::as_str).collect();
    let mut registered = registered_codes(connection, state, &asked)?;
    Ok(codes
        .into_iter()
        .map(|asked| {
            let (region, former_code) = found.remove(&asked).unzip();
            FoundRegion {
                registered_codes: registered.remove(&asked).unwrap_or_default(),
                asked,
                region,
                former_code: former_code.flatten(),
            }
        })
        .collect())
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
        assert_eq!(Level::of_code("9900000000"), Level::Sido);
        assert_eq!(Level::of_code("9999900000"), Level::Sigungu);
        assert_eq!(Level::of_code("9999910100"), Level::LegalDong);
        assert_eq!(Level::of_code("9999910121"), Level::Ri);
        assert_eq!(padded("99"), "9900000000");
        assert_eq!(padded("99999101"), "9999910100");
    }
}
