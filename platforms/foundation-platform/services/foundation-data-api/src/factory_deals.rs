//! `GET /v1/factory-deals?complex_ids=` or `?legal_dong_code=`: what factories and warehouses sold for in the 법정동
//! industrial complexes stand in, or in one 법정동, year by year, with the newest deals. Computed from the copy when
//! asked.

use axum::{
    extract::{Query, State},
    Json,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{
    deal_regions::{asked_for, codes_under, DealRegion},
    places::with,
    search::Refusal,
    AppState,
};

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
/// No `regions`: neither a boundary nor an official source we hold says which 법정동 they are in, or the code asked for
/// is not one in force.
/// `regions` and no `years`: no deal was reported there.
#[derive(Debug, Serialize, ToSchema)]
pub struct FactoryDealsResponse {
    /// The 법정동 the figures are of: with a boundary, the one with the most of its parcels first, else in the order the
    /// complexes' official address says them.
    pub regions: Vec<DealRegion>,
    /// The complexes are in more than `regions`: the official words name another town, or a part of theirs, and no 법정동
    /// of it. False with no `regions`.
    pub regions_partial: bool,
    /// By year, the oldest first; a year without a deal is left out, and the last is still going on.
    pub years: Vec<DealYear>,
    /// The newest 20 deals, the newest first.
    pub recent: Vec<FactoryDeal>,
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
    let asked = asked_for(params.complex_ids, params.legal_dong_code)?;
    let (regions, regions_partial) = asked.regions(&state).await?;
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
        regions_partial,
        years,
        recent,
    }))
}

/// The years and the newest deals of the 법정동 `codes` (separated by commas) in `table`.
///
/// # Errors
/// The deals' copy cannot be read.
fn deals_of(
    connection: &duckdb::Connection,
    table: &str,
    codes: &str,
) -> anyhow::Result<(Vec<DealYear>, Vec<FactoryDeal>)> {
    let codes = codes_under(codes);
    // The span is what lets the copy, kept in code order, skip the rest of the country.
    let deals = format!(
        "{table} WHERE code BETWEEN list_min(string_split($1, ',')) AND list_max(string_split($1, ',')) \
           AND code IN (SELECT unnest(string_split($1, ',')))"
    );
    let years = connection
        .prepare(&format!(
            "SELECT CAST(year(deal_date) AS INTEGER) AS y, count(*), count(*) FILTER (WHERE land_area_m2 > 0), \
                    round(quantile_cont(deal_amount_10k_krw / land_area_m2, 0.5) FILTER (WHERE land_area_m2 > 0), 1), \
                    round(quantile_cont(deal_amount_10k_krw / building_area_m2, 0.5) \
                      FILTER (WHERE building_area_m2 > 0), 1) \
             FROM {deals} GROUP BY y ORDER BY y"
        ))?
        .query_map([&codes], |row| {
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
        .query_map([&codes], |row| {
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
