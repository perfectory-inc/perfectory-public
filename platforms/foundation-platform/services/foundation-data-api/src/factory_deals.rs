//! `GET /v1/factory-deals?complex_ids=` or `?legal_dong_code=`: what factories and warehouses sold for in the 법정동
//! industrial complexes stand in, or in one 법정동, year by year, with the newest deals. Computed from the copy when
//! asked.

use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use duckdb::params;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{
    places::{holds, with, with_copy},
    search::Refusal,
    AppState,
};

/// How many complexes one request takes: one drawn by its parts is asked for by all of theirs.
const COMPLEXES: usize = 100;
/// How many of the newest deals the answer lists, as a parcel's document does.
const RECENT: usize = 20;

/// The query: one of the two.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct FactoryDealsParams {
    /// Industrial complex ids separated by commas, at most 100: a complex's own and, for one drawn by its parts, its
    /// `part_complex_ids`.
    pub complex_ids: Option<String>,
    /// A 10-digit legal-dong code in force: the first ten digits of a parcel's current PNU.
    pub legal_dong_code: Option<String>,
}

/// The deals of the 법정동 the complexes are in, not of the complexes: the source masks a deal's lot number.
///
/// No `regions`: no official source we hold says which 법정동 they are in, or the code asked for is not one in force.
/// `regions` and no `years`: no deal was reported there.
#[derive(Debug, Serialize, ToSchema)]
pub struct FactoryDealsResponse {
    /// The 법정동 the figures are of, in the order the complexes' official address says them.
    pub regions: Vec<DealRegion>,
    /// By year, the oldest first; a year without a deal is left out, and the last is still going on.
    pub years: Vec<DealYear>,
    /// The newest 20 deals, the newest first.
    pub recent: Vec<FactoryDeal>,
}

/// A 법정동 the complexes are in: a 읍 or 면 whole where the address says no 리 of it.
#[derive(Debug, Serialize, ToSchema)]
pub struct DealRegion {
    /// The 10-digit legal-dong code.
    pub legal_dong_code: String,
    /// Its name.
    pub name: Option<String>,
    /// Its name with the regions above it.
    pub full_name: Option<String>,
}

/// The deals of one year, the cancelled ones left out. Prices are medians in 10,000 KRW a square metre.
#[derive(Debug, Serialize, ToSchema)]
pub struct DealYear {
    /// The year of the contracts.
    pub year: i32,
    /// How many deals.
    pub deal_count: i64,
    /// How many of them give a land area: what `land_price_per_m2_10k_krw` is the median of.
    pub land_deal_count: i64,
    /// Price over land area.
    pub land_price_per_m2_10k_krw: Option<f64>,
    /// Price over building area.
    pub building_price_per_m2_10k_krw: Option<f64>,
}

/// A deal as its source gives it.
#[derive(Debug, Serialize, ToSchema)]
pub struct FactoryDeal {
    /// The contract's date.
    pub deal_date: String,
    /// The 법정동 it is in.
    pub legal_dong_code: String,
    /// The lot number, masked by the source.
    pub jibun_raw: Option<String>,
    /// The price in 10,000 KRW.
    pub deal_amount_10k_krw: i64,
    /// The land's area; none for a unit of a building.
    pub land_area_m2: Option<f64>,
    /// The building's area.
    pub building_area_m2: Option<f64>,
    /// `일반` or `집합`.
    pub building_type: Option<String>,
    /// The building's use.
    pub building_use: Option<String>,
    /// The land's zoning.
    pub land_use: Option<String>,
    /// The year it was built.
    pub build_year: Option<i32>,
    /// The floor.
    pub floor: Option<String>,
    /// `지분` when a share was sold.
    pub share_dealing_type: Option<String>,
}

/// What factories and warehouses sold for in the 법정동 industrial complexes stand in, or in one 법정동.
///
/// # Errors
/// Neither or both asked for, no id, too many, or not a code (400), or the copy did not answer (503).
#[utoipa::path(
    get,
    path = "/v1/factory-deals",
    security(()),
    params(FactoryDealsParams),
    responses(
        (status = 200, description = "The deals of the 법정동; no `regions` when it is not known, no `years` when no deal was reported", body = FactoryDealsResponse),
        (status = 400, description = "Not one of 1 to 100 complex ids separated by commas and a 10-digit legal-dong code"),
        (status = 503, description = "The registry copy is missing or did not answer")
    )
)]
pub async fn factory_deals(
    State(state): State<AppState>,
    Query(params): Query<FactoryDealsParams>,
) -> Result<Json<FactoryDealsResponse>, Refusal> {
    let asked = asked_for(params)?;
    let regions = with_copy(&state, move |state, connection| match &asked {
        Asked::Complexes(ids) => regions_of(connection, state, ids),
        Asked::Dong(code) => region_of(connection, &state.regions.table, code),
    })
    .await?;
    // No deals' copy until their lane's first run.
    let (years, recent) = if regions.is_empty() || state.deals.now().is_none() {
        (Vec::new(), Vec::new())
    } else {
        let codes = regions
            .iter()
            .map(|region| region.legal_dong_code.as_str())
            .collect::<Vec<_>>()
            .join(",");
        with(&state, &state.deals, move |state, connection| {
            deals_of(connection, &state.deal_table, &codes)
        })
        .await?
    };
    Ok(Json(FactoryDealsResponse {
        regions,
        years,
        recent,
    }))
}

/// Whose deals are asked for.
enum Asked {
    /// The 법정동 of the complexes of these ids, which came separated by commas.
    Complexes(String),
    /// The 법정동 of this code.
    Dong(String),
}

/// The one thing `params` asks for.
///
/// # Errors
/// It asks for nothing or for two things, or says it wrongly (400).
fn asked_for(params: FactoryDealsParams) -> Result<Asked, Refusal> {
    let refused = |why: String| Err(Refusal(StatusCode::BAD_REQUEST, why));
    match (params.complex_ids, params.legal_dong_code) {
        (Some(ids), None) => {
            if ids.split(',').count() > COMPLEXES || ids.split(',').any(str::is_empty) {
                return refused(format!(
                    "complex_ids must be 1 to {COMPLEXES} complex ids separated by commas"
                ));
            }
            Ok(Asked::Complexes(ids))
        }
        (None, Some(code)) => {
            if code.len() != 10 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                return refused("legal_dong_code must be 10 digits".to_owned());
            }
            Ok(Asked::Dong(code))
        }
        _ => refused("one of complex_ids and legal_dong_code".to_owned()),
    }
}

/// The 법정동 of `code` in `table`, the regions in force; none when it is not one.
///
/// # Errors
/// The registry copy cannot be read.
fn region_of(
    connection: &duckdb::Connection,
    table: &str,
    code: &str,
) -> anyhow::Result<Vec<DealRegion>> {
    let region = connection
        .prepare(&format!(
            "SELECT code, name, full_name FROM {table} WHERE code = ?"
        ))?
        .query_map([code], region)?
        .collect::<Result<_, _>>()?;
    Ok(region)
}

/// A row of a code, a name and a full name.
fn region(row: &duckdb::Row<'_>) -> duckdb::Result<DealRegion> {
    Ok(DealRegion {
        legal_dong_code: row.get(0)?,
        name: row.get(1)?,
        full_name: row.get(2)?,
    })
}

/// The 법정동 the complexes `ids` (separated by commas) are in, in the copy's order.
///
/// # Errors
/// The registry copy cannot be read.
fn regions_of(
    connection: &duckdb::Connection,
    state: &AppState,
    ids: &str,
) -> anyhow::Result<Vec<DealRegion>> {
    if !holds(connection, &state.complex_region_table)? {
        return Ok(Vec::new());
    }
    let regions = connection
        .prepare(&format!(
            "SELECT c.code, any_value(r.name), any_value(r.full_name) \
             FROM {} c LEFT JOIN {} r ON r.code = c.code \
             WHERE list_contains(string_split(?, ','), c.complex_id) \
             GROUP BY c.code ORDER BY min(c.rowid)",
            state.complex_region_table, state.regions.table
        ))?
        .query_map([ids], region)?
        .collect::<Result<_, _>>()?;
    Ok(regions)
}

/// The years and the newest deals of the 법정동 `codes` (separated by commas) in `table`: a 읍 or 면 is all its 리.
///
/// # Errors
/// The deals' copy cannot be read.
fn deals_of(
    connection: &duckdb::Connection,
    table: &str,
    codes: &str,
) -> anyhow::Result<(Vec<DealYear>, Vec<FactoryDeal>)> {
    let deals = format!(
        "{table} WHERE len(list_intersect([code, left(code, 8) || '00'], string_split(?, ','))) > 0"
    );
    let years = connection
        .prepare(&format!(
            "SELECT CAST(year(deal_date) AS INTEGER) AS y, count(*), count(*) FILTER (WHERE land_area_m2 > 0), \
                    round(quantile_cont(deal_amount_10k_krw / land_area_m2, 0.5) FILTER (WHERE land_area_m2 > 0), 1), \
                    round(quantile_cont(deal_amount_10k_krw / building_area_m2, 0.5) \
                      FILTER (WHERE building_area_m2 > 0), 1) \
             FROM {deals} GROUP BY y ORDER BY y"
        ))?
        .query_map([codes], |row| {
            Ok(DealYear {
                year: row.get(0)?,
                deal_count: row.get(1)?,
                land_deal_count: row.get(2)?,
                land_price_per_m2_10k_krw: row.get(3)?,
                building_price_per_m2_10k_krw: row.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let recent = connection
        .prepare(&format!(
            "SELECT strftime(deal_date, '%Y-%m-%d'), code, jibun_raw, deal_amount_10k_krw, land_area_m2, \
                    building_area_m2, building_type, building_use, land_use, build_year, floor, share_dealing_type \
             FROM {deals} ORDER BY deal_date DESC, code, rowid LIMIT {RECENT}"
        ))?
        .query_map(params![codes], |row| {
            Ok(FactoryDeal {
                deal_date: row.get(0)?,
                legal_dong_code: row.get(1)?,
                jibun_raw: row.get(2)?,
                deal_amount_10k_krw: row.get(3)?,
                land_area_m2: row.get(4)?,
                building_area_m2: row.get(5)?,
                building_type: row.get(6)?,
                building_use: row.get(7)?,
                land_use: row.get(8)?,
                build_year: row.get(9)?,
                floor: row.get(10)?,
                share_dealing_type: row.get(11)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok((years, recent))
}
