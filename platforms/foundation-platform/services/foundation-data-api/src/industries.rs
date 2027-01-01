//! `GET /v1/industries`: the industries and the words said for them. `GET /v1/industries/regions?level=`: how many
//! registered factories of each region report no industry or are not on the map.

use std::{collections::BTreeMap, sync::LazyLock};

use arrow_array::{types::Int64Type, RecordBatch};
use axum::{
    extract::Query,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use foundation_contracts::factories::Industry;
use foundation_serving_files::shape::{texts, KEY};
use foundation_shared_kernel::industry_codes::{industry_codes, IndustryCodes};
use serde::{Deserialize, Serialize};
use serde_json::value::{to_raw_value, RawValue};
use utoipa::{IntoParams, ToSchema};

use crate::{
    refusal::Refusal,
    regions::{padded, Level, Regions},
    routes::{told, Named, KEPT},
    serving::{numbers, Of, Reading, Table, FACTORY_REGION},
};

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

/// The code of the factories whose address names no region.
const NO_REGION: &str = "0000000000";

/// The factories of each 법정동 of no known industry and those not on the map. One whose address names its 시군구 alone
/// is under that one's code.
#[derive(Debug)]
pub struct FactoryRegions(BTreeMap<String, [i64; 2]>);

impl Table<1> for FactoryRegions {
    const OF: [Of; 1] = [(FACTORY_REGION, &[KEY, "unknown_industry", "unplaced"])];

    fn of([counted]: [Vec<RecordBatch>; 1]) -> anyhow::Result<Self> {
        let mut regions = BTreeMap::new();
        for rows in &counted {
            let codes = texts(rows, KEY)?;
            let unknown_industry = numbers::<Int64Type>(rows, "unknown_industry")?;
            let unplaced = numbers::<Int64Type>(rows, "unplaced")?;
            for row in 0..rows.num_rows() {
                let counts = [unknown_industry.value(row), unplaced.value(row)];
                regions.insert(codes.value(row).to_owned(), counts);
            }
        }
        Ok(Self(regions))
    }
}

impl FactoryRegions {
    /// The regions of `level` whose code starts with `under`, as `regions` names them.
    fn counted(&self, level: Level, under: &str, regions: &Regions) -> IndustryRegionsResponse {
        let mut counted: Vec<(&str, [i64; 2])> = Vec::new();
        let mut no_region_factory_count = 0;
        let under = self
            .0
            .range(under.to_owned()..)
            .take_while(|(code, _)| code.starts_with(under));
        for (code, [unknown_industry, unplaced]) in under {
            let of_none = if level == Level::Sigungu {
                code == NO_REGION
            } else {
                // A factory of a 시군구 alone is of none of its 읍면동.
                code.get(5..8) == Some("000")
            };
            if of_none {
                no_region_factory_count += unplaced;
                continue;
            }
            let region = code.get(..level.prefix_length()).unwrap_or(code);
            if counted.last().is_none_or(|(last, _)| *last != region) {
                counted.push((region, [0; 2]));
            }
            if let Some((_, counts)) = counted.last_mut() {
                counts[0] += unknown_industry;
                counts[1] += unplaced;
            }
        }
        let regions = counted
            .into_iter()
            .filter_map(|(code, [unknown_industry, unplaced])| {
                let region = regions.named(&padded(code))?;
                Some(IndustryRegion {
                    code: code.to_owned(),
                    name: region.full_name.clone(),
                    lat: region.lat,
                    lon: region.lon,
                    unknown_industry_factory_count: unknown_industry,
                    unplaced_factory_count: unplaced,
                })
            })
            .collect();
        IndustryRegionsResponse {
            regions,
            no_region_factory_count,
        }
    }
}

/// How many registered factories of each region have no known industry or no place on the map.
///
/// # Errors
/// Not a level, or `under` is not a 시군구 code or stands without `level=dong` (400), or no edition was read yet (503).
#[utoipa::path(
    get,
    path = "/v1/industries/regions",
    security(()),
    params(IndustryRegionParams),
    responses(
        (status = 200, description = "The regions of the level, by code", body = IndustryRegionsResponse),
        (status = 400, description = "Not `level=sigungu`, or `level=dong` with `under` a 5-digit 시군구 code"),
        (status = 503, description = "No edition was read yet")
    )
)]
pub async fn industry_regions(
    reading: Reading,
    Extension(named): Extension<Named>,
    Query(params): Query<IndustryRegionParams>,
) -> Result<Response, Refusal> {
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
    let open = reading.open();
    let counted = open.factory_regions.counted(level, &under, &open.regions);
    Ok(told(&reading, named, counted))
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

/// The answer of [`industries`]: the release's own, whichever edition is in service.
static INDUSTRIES: LazyLock<serde_json::Result<Box<RawValue>>> =
    LazyLock::new(|| to_raw_value(&industries_of(&industry_codes()?)));

/// The industries of 한국표준산업분류 11차 and the words people say for them.
///
/// # Errors
/// The contract in the program is not one (500).
#[utoipa::path(
    get,
    path = "/v1/industries",
    security(()),
    responses((status = 200, description = "The words said for an industry, and every industry by division", body = IndustriesResponse))
)]
pub async fn industries() -> Result<Response, Refusal> {
    let industries = INDUSTRIES
        .as_ref()
        .map_err(|error| Refusal(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    Ok(([(header::CACHE_CONTROL, KEPT)], Json(industries)).into_response())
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
