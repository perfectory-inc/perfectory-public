//! `GET /v1/factories/points`: every registered factory as a point of its parcel with the industry it reports, one
//! answer the map's industry layer filters by itself. `GET /v1/industries/regions?level=`: how many factories of each
//! region report no industry or are not on the map. `GET /v1/industries`: the industries and the words said for them.
//! The first two are read from the factory points' file when asked.

use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use foundation_publisher_silver::industry_codes::IndustryCodes;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{places::with, regions::Level, search::Refusal, AppState};

/// The file's tables.
#[derive(Debug, Deserialize)]
pub struct FactoryPointTables {
    points_table: String,
    regions_table: String,
}

impl FactoryPointTables {
    /// Every table of the file: one without any of them is not served.
    pub fn tables(&self) -> [&str; 2] {
        [&self.points_table, &self.regions_table]
    }
}

/// The registered factories as points, column by column: the `n`th of every list from `lon` on is of one point, one of
/// the factories of one industry and size on one parcel.
///
/// The points stand in the order of `industry`, those of `-1` first, and `industries` in that of the codes: both orders
/// are kept, so the points of one industry lie together and those of a division too.
#[derive(Debug, Default, Serialize, ToSchema)]
pub struct FactoryPoints {
    /// The industries the points report, by code: five digits of 한국표준산업분류 11차 and its name.
    pub industries: Vec<Industry>,
    /// Longitude of the parcel's marker point.
    pub lon: Vec<f64>,
    /// Latitude of the same point.
    pub lat: Vec<f64>,
    /// The parcel.
    pub pnu: Vec<String>,
    /// The place in `industries` of the industry the factories report; `-1` when none is known. A factory that reports
    /// two is a point of each.
    pub industry: Vec<i32>,
    /// The workers of a factory: `0` not known, `1` under 10, `2` 10 to 49, `3` 50 to 299, `4` 300 and more.
    pub size: Vec<i8>,
    /// How many factories the point is.
    pub count: Vec<i32>,
    /// Whether the factory register names an industrial complex for them.
    pub in_complex: Vec<bool>,
}

/// An industry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Industry {
    /// Its code of 한국표준산업분류 11차.
    pub code: String,
    /// Its name.
    pub name: String,
}

/// Every registered factory on the map, with the industry its company reports to the employment and accident insurance.
///
/// # Errors
/// The factory points are not there yet or did not answer (503).
#[utoipa::path(
    get,
    path = "/v1/factories/points",
    security(()),
    responses(
        (status = 200, description = "Every registered factory that stands at a point, column by column; the same answer to everyone until the factories change", body = FactoryPoints),
        (status = 503, description = "The factory points are missing or did not answer")
    )
)]
pub async fn factory_points(State(state): State<AppState>) -> Result<Json<FactoryPoints>, Refusal> {
    with(&state, &state.factory_points, |state, connection| {
        points_of(
            connection,
            &state.factory_point_tables.points_table,
            &state.industries,
        )
    })
    .await
    .map(Json)
}

/// The points of `table`, their industries named by `codes`.
///
/// # Errors
/// The file cannot be read.
fn points_of(
    connection: &duckdb::Connection,
    table: &str,
    codes: &IndustryCodes,
) -> anyhow::Result<FactoryPoints> {
    let mut points = FactoryPoints::default();
    let mut statement = connection.prepare(&format!(
        "SELECT industry, lon, lat, pnu, size, factories, in_complex FROM {table} \
         ORDER BY industry NULLS FIRST, pnu, size, in_complex"
    ))?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(code) = row.get::<_, Option<String>>(0)? {
            if points
                .industries
                .last()
                .is_none_or(|last| last.code != code)
            {
                points.industries.push(Industry {
                    // A code the lane's edition of the table held and this one does not is said by itself.
                    name: codes.codes.get(&code).unwrap_or(&code).clone(),
                    code,
                });
            }
        }
        points
            .industry
            .push(i32::try_from(points.industries.len())? - 1);
        points.lon.push(row.get(1)?);
        points.lat.push(row.get(2)?);
        points.pnu.push(row.get(3)?);
        points.size.push(row.get(4)?);
        points.count.push(row.get(5)?);
        points.in_complex.push(row.get(6)?);
    }
    Ok(points)
}

/// The query.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct IndustryRegionParams {
    /// `sigungu`: every 시군구. `dong`: the 읍면동 of the 시군구 `under`.
    pub level: String,
    /// A 시군구 code (5 digits), with `level=dong` alone.
    pub under: Option<String>,
}

/// How many registered factories of each region the map cannot tell the industry or the place of.
#[derive(Debug, Serialize, ToSchema)]
pub struct IndustryRegionsResponse {
    /// By code; a region without a registered factory is left out.
    pub regions: Vec<IndustryRegion>,
    /// The factories whose address does not say which of the regions they are in; none of them is on the map.
    pub no_region_factory_count: i64,
}

/// A region and its registered factories.
#[derive(Debug, Serialize, ToSchema)]
pub struct IndustryRegion {
    /// Its code: 5 digits of a 시군구, 8 of an 읍면동.
    pub code: String,
    /// Its name with the regions above it.
    pub name: String,
    /// Its centre; of a 시군구, that of the 읍면동 nearest its middle.
    pub lat: Option<f64>,
    /// Longitude of the same point.
    pub lon: Option<f64>,
    /// The factories no industry is reported for, or that no workplace could be matched with; on the map or not.
    pub unknown_industry_factory_count: i64,
    /// The factories no parcel or no point of it was found for: not on the map.
    pub unplaced_factory_count: i64,
}

/// How many registered factories of each region have no known industry or no place on the map.
///
/// # Errors
/// Not a level, or `under` is not a 시군구 code or stands without `level=dong` (400), or a copy is not there yet or did
/// not answer (503).
#[utoipa::path(
    get,
    path = "/v1/industries/regions",
    security(()),
    params(IndustryRegionParams),
    responses(
        (status = 200, description = "The regions of the level, by code", body = IndustryRegionsResponse),
        (status = 400, description = "Not `level=sigungu`, or `level=dong` with `under` a 5-digit 시군구 code"),
        (status = 503, description = "The registry copy or the factory points are missing or did not answer")
    )
)]
pub async fn industry_regions(
    State(state): State<AppState>,
    Query(params): Query<IndustryRegionParams>,
) -> Result<Json<IndustryRegionsResponse>, Refusal> {
    let (level, under) = match (params.level.as_str(), params.under) {
        ("sigungu", None) => (Level::Sigungu, String::new()),
        ("dong", Some(code)) if code.len() == 5 && code.bytes().all(|b| b.is_ascii_digit()) => {
            (Level::LegalDong, code)
        }
        _ => {
            return Err(Refusal(
                StatusCode::BAD_REQUEST,
                "ask level=sigungu, or level=dong with under= a 5-digit 시군구 code".to_owned(),
            ))
        }
    };
    let registry = state.copy.now().ok_or_else(|| {
        Refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "the copy is unavailable".to_owned(),
        )
    })?;
    with(&state, &state.factory_points, move |state, connection| {
        regions_of(
            connection,
            &state.factory_point_tables.regions_table,
            &registry.table(&state.regions.table),
            level,
            &under,
        )
    })
    .await
    .map(Json)
}

/// The regions of `level` whose code starts with `under`, from the `counted` 법정동 and the names of `regions`.
///
/// # Errors
/// A copy cannot be read.
fn regions_of(
    connection: &duckdb::Connection,
    counted: &str,
    regions: &str,
    level: Level,
    under: &str,
) -> anyhow::Result<IndustryRegionsResponse> {
    let digits = level.prefix_length();
    // A factory of a 시군구 alone is of none of its 읍면동.
    let of_region = format!("rpad(left(code, {digits}), 10, '0')");
    let known = if level == Level::Sigungu {
        "code IS NOT NULL"
    } else {
        "substr(code, 6, 3) <> '000'"
    };
    let found = connection
        .prepare(&format!(
            "SELECT left(r.code, {digits}), r.full_name, r.lat, r.lon, c.unknown, c.unplaced \
             FROM (SELECT {of_region} AS code, sum(unknown_industry)::BIGINT AS unknown, sum(unplaced)::BIGINT AS unplaced \
                   FROM {counted} WHERE {known} AND starts_with(code, $1) GROUP BY 1) c \
             JOIN {regions} r ON r.code = c.code ORDER BY r.code"
        ))?
        .query_map([under], |row| {
            Ok(IndustryRegion {
                code: row.get(0)?,
                name: row.get(1)?,
                lat: row.get(2)?,
                lon: row.get(3)?,
                unknown_industry_factory_count: row.get(4)?,
                unplaced_factory_count: row.get(5)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let no_region_factory_count = connection.query_row(
        &format!(
            "SELECT coalesce(sum(unplaced), 0)::BIGINT FROM {counted} \
             WHERE (code IS NULL AND $1 = '') OR (NOT ({known}) AND starts_with(code, $1))"
        ),
        [under],
        |row| row.get(0),
    )?;
    Ok(IndustryRegionsResponse {
        regions: found,
        no_region_factory_count,
    })
}

/// The industries.
#[derive(Debug, Serialize, ToSchema)]
pub struct IndustriesResponse {
    /// The words people say for an industry, in the order to show them.
    pub popular: Vec<PopularIndustry>,
    /// The two-digit divisions by code.
    pub divisions: Vec<IndustryDivision>,
}

/// A word people say and the industry it is said for.
#[derive(Debug, Serialize, ToSchema)]
pub struct PopularIndustry {
    /// The word.
    pub term: String,
    /// The code: two to five digits, the start of the five-digit codes it covers.
    pub code: String,
    /// The industry's own name.
    pub name: String,
}

/// A two-digit division and the industries under it.
#[derive(Debug, Serialize, ToSchema)]
pub struct IndustryDivision {
    /// Two digits.
    pub code: String,
    /// Its name.
    pub name: String,
    /// The five-digit industries that start with it, by code.
    pub industries: Vec<Industry>,
}

/// The industries of 한국표준산업분류 11차 and the words people say for them.
#[utoipa::path(
    get,
    path = "/v1/industries",
    security(()),
    responses((status = 200, description = "The words said for an industry, and every industry by division", body = IndustriesResponse))
)]
pub async fn industries(State(state): State<AppState>) -> Json<IndustriesResponse> {
    Json(industries_of(&state.industries))
}

/// [`industries`] of the contract's `codes`.
fn industries_of(codes: &IndustryCodes) -> IndustriesResponse {
    IndustriesResponse {
        popular: codes
            .popular
            .iter()
            .map(|word| PopularIndustry {
                term: word.term.clone(),
                code: word.code.clone(),
                name: codes.codes.get(&word.code).cloned().unwrap_or_default(),
            })
            .collect(),
        divisions: codes
            .of_length(2)
            .map(|(code, name)| IndustryDivision {
                code: code.to_owned(),
                name: name.to_owned(),
                industries: codes
                    .of_length(5)
                    .filter(|(industry, _)| industry.starts_with(code))
                    .map(|(code, name)| Industry {
                        code: code.to_owned(),
                        name: name.to_owned(),
                    })
                    .collect(),
            })
            .collect(),
    }
}
