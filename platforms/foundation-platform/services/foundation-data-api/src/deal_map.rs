//! What a map draws of the deals: `GET /v1/deals/regions` from afar, every 시군구 or 읍면동 with its last year's count
//! and price, and `GET /v1/deals/cells/14/{x}/{y}` near, the deals on their own parcels, a square of the map at a time.
//!
//! A deal whose parcel is not known counts in its region and is on no parcel: `placed_deal_count` tells how many are.
//! The addresses are few and name no filter, so the edge and the browser keep their answers; the screen filters.

use std::time::SystemTime;

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Path, Query, State,
    },
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{
    deals::{
        area_price, as_of, days, named, price_of, priced, AreaPrice, DealKind, PriceBasis, SoldPart,
    },
    places::with,
    regions::Level,
    search::Refusal,
    AppState,
};

/// The most deals one square lists.
const OF_A_CELL: i64 = 20_000;

/// The query of the regions.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DealRegionsParams {
    /// What was sold.
    pub kind: DealKind,
    /// How far from the ground.
    pub level: DealRegionLevel,
}

/// The regions the deals are counted by.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DealRegionLevel {
    /// 시군구.
    Sigungu,
    /// 읍면동, a 읍 or 면 with all its 리.
    LegalDong,
}

/// Every region with a deal of the kind in the last year held.
#[derive(Debug, Serialize, ToSchema)]
pub struct DealRegionsResponse {
    /// The kind asked for.
    pub kind: DealKind,
    /// The level asked for.
    pub level: DealRegionLevel,
    /// The first day of the contracts counted: a year to the last.
    pub from: Option<String>,
    /// The day of the newest contract of the kind held anywhere in the country, the last days not whole yet: a deal is
    /// reported up to 30 days after its contract. None when it is over a year old.
    pub to: Option<String>,
    /// By code; one without a deal is left out.
    pub regions: Vec<RegionDeals>,
}

/// The deals of one region.
#[derive(Debug, Serialize, ToSchema)]
pub struct RegionDeals {
    /// The code in force: 5 digits of a 시군구, 8 of a 읍면동.
    pub code: String,
    /// Its name.
    pub name: String,
    /// The latitude (WGS 84) of its middle, as `/v1/regions` gives it; none when it has none.
    pub lat: Option<f64>,
    /// The longitude of the same point.
    pub lon: Option<f64>,
    /// How many deals, with or without a known parcel.
    pub deal_count: i64,
    /// What sold whole, over its land.
    pub whole_price: AreaPrice,
    /// What sold by the unit, over the unit's own area.
    pub unit_price: AreaPrice,
    /// How many of them `/v1/deals/cells` has on a parcel.
    pub placed_deal_count: i64,
}

/// What each 시군구 or 읍면동 of the country sold for in the last year held.
///
/// # Errors
/// Not a kind and a level (400), or the registry copy or the deals' files are missing or did not answer (503).
#[utoipa::path(
    get,
    path = "/v1/deals/regions",
    security(()),
    params(DealRegionsParams),
    responses(
        (status = 200, description = "Every region with a deal of the kind", body = DealRegionsResponse),
        (status = 400, description = "Not a kind and a level"),
        (status = 503, description = "The registry copy or the deals' files are missing or did not answer")
    )
)]
pub async fn deal_regions(
    State(state): State<AppState>,
    params: Result<Query<DealRegionsParams>, QueryRejection>,
) -> Result<Json<DealRegionsResponse>, Refusal> {
    let Query(DealRegionsParams { kind, level }) =
        params.map_err(|refused| Refusal(StatusCode::BAD_REQUEST, refused.body_text()))?;
    let registry = state.copy.now().ok_or_else(|| {
        Refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "the copy is unavailable".to_owned(),
        )
    })?;
    let today = days(SystemTime::now());
    with(&state, &state.deal_years, move |state, connection| {
        let tables = RegionTables {
            deals: kind.table(),
            mapped: &state.mapped_table,
            regions: &registry.table(&state.regions.table),
            moves: &registry.table(&state.regions.moves_table),
            moved_status: &state.regions.current_status,
        };
        by_region(connection, &tables, (kind, level), today)
    })
    .await
    .map(Json)
}

/// What the regions' deals are read from.
struct RegionTables<'a> {
    deals: &'a str,
    mapped: &'a str,
    regions: &'a str,
    moves: &'a str,
    moved_status: &'a str,
}

/// The deals of `kind` by the regions of `level`, of the year before the newest contract held on the day `today`.
fn by_region(
    connection: &duckdb::Connection,
    tables: &RegionTables<'_>,
    (kind, level): (DealKind, DealRegionLevel),
    today: u64,
) -> anyhow::Result<DealRegionsResponse> {
    let mut answer = DealRegionsResponse {
        kind,
        level,
        from: None,
        to: as_of(connection, tables.deals, today)?,
        regions: Vec::new(),
    };
    let Some(to) = &answer.to else {
        return Ok(answer);
    };
    let from: String = connection.query_row(
        "SELECT strftime(CAST(? AS DATE) - INTERVAL 1 YEAR + INTERVAL 1 DAY, '%Y-%m-%d')",
        [to],
        |row| row.get(0),
    )?;
    let digits = match level {
        DealRegionLevel::Sigungu => Level::Sigungu,
        DealRegionLevel::LegalDong => Level::LegalDong,
    }
    .prefix_length();
    let RegionTables {
        deals,
        mapped,
        regions,
        moves,
        moved_status,
    } = tables;
    // A deal lies under the code its report was given: read as the one that code became.
    let code = format!("left(coalesce(m.current_code, d.legal_dong_code), {digits})");
    let of_year = format!(
        "LEFT JOIN {moves} m ON m.code = d.legal_dong_code AND m.status = '{moved_status}' \
         WHERE d.deal_date BETWEEN DATE '{from}' AND DATE '{to}'"
    );
    answer.regions = connection
        .prepare(&format!(
            "WITH sold(code, deals, whole, whole_price, units, unit_price) AS (SELECT {code}, count(*), {}, {} FROM (SELECT *, {} FROM {deals}) d {of_year} GROUP BY 1), \
                  placed AS (SELECT {code} AS code, count(*) AS deals FROM {mapped} d {of_year} AND d.kind = '{deals}' GROUP BY 1) \
             SELECT s.code, r.name, r.lat, r.lon, s.deals, s.whole, s.whole_price, s.units, s.unit_price, coalesce(p.deals, 0) \
             FROM sold s JOIN {regions} r ON r.code = rpad(s.code, 10, '0') LEFT JOIN placed p ON p.code = s.code \
             ORDER BY s.code",
            price_of("whole"),
            price_of("unit"),
            priced(&format!("'{deals}' = 'land'"))
        ))?
        .query_map([], |row| {
            Ok(RegionDeals {
                code: row.get(0)?,
                name: row.get(1)?,
                lat: row.get(2)?,
                lon: row.get(3)?,
                deal_count: row.get(4)?,
                whole_price: area_price(row, 5, PriceBasis::Land)?,
                unit_price: area_price(row, 7, PriceBasis::Building)?,
                placed_deal_count: row.get(9)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    answer.from = Some(from);
    Ok(answer)
}

/// The deals on the parcels of one square of the map, each list a column: the first `deal_count` of `deals` are of the
/// first parcel, the next of the second, and so on.
#[derive(Debug, Default, Serialize, ToSchema)]
pub struct DealCell {
    /// The parcels with a deal.
    pub parcels: DealParcels,
    /// Their deals, the newest first on each.
    pub deals: CellDeals,
    /// How many deals of the square are not listed: the oldest ones past 20,000.
    pub left_out_deal_count: i64,
}

/// The parcels of a square, a place of each list a parcel.
#[derive(Debug, Default, Serialize, ToSchema)]
pub struct DealParcels {
    /// Its number, by the 법정동 code in force.
    pub pnu: Vec<String>,
    /// The latitude (WGS 84) of the point inside it a map marker stands on.
    pub lat: Vec<f64>,
    /// The longitude of that point.
    pub lon: Vec<f64>,
    /// How many of `deals` are its own.
    pub deal_count: Vec<usize>,
}

/// The deals of a square, a place of each list a deal.
#[derive(Debug, Default, Serialize, ToSchema)]
pub struct CellDeals {
    /// What was sold.
    pub kind: Vec<DealKind>,
    /// What of the parcel was sold.
    pub sold: Vec<SoldPart>,
    /// The contract's date.
    pub deal_date: Vec<String>,
    /// The price in 10,000 KRW.
    pub amount_10k_krw: Vec<i64>,
    /// The price over the area `price_basis` names; none when the deal does not give it.
    pub price_10k_krw_per_m2: Vec<Option<f64>>,
    /// The area the price is over; none when the source does not say what was sold.
    pub price_basis: Vec<Option<PriceBasis>>,
    /// Whether the parcel is worked out from a masked lot number, not given by the source.
    pub estimated: Vec<bool>,
}

/// The deals on the parcels of one square of the map: `x` and `y` are a web map tile's at zoom 14, about 2 km a side.
///
/// # Errors
/// Not a tile's numbers (400), or the deals' files are missing or did not answer (503).
#[utoipa::path(
    get,
    path = "/v1/deals/cells/14/{x}/{y}",
    security(()),
    params(
        ("x" = u16, Path, description = "The tile's column, from the west"),
        ("y" = u16, Path, description = "The tile's row, from the north")
    ),
    responses(
        (status = 200, description = "The deals of the square; empty lists when it has none", body = DealCell),
        (status = 400, description = "Not a tile's numbers"),
        (status = 503, description = "The deals' files are missing or did not answer")
    )
)]
pub async fn deal_cell(
    State(state): State<AppState>,
    square: Result<Path<(u16, u16)>, PathRejection>,
) -> Result<Json<DealCell>, Refusal> {
    let Path(square) =
        square.map_err(|refused| Refusal(StatusCode::BAD_REQUEST, refused.body_text()))?;
    with(&state, &state.deal_years, move |state, connection| {
        cell(connection, &state.mapped_table, square, OF_A_CELL)
    })
    .await
    .map(Json)
}

/// The newest `most` deals of `mapped` in the square `(x, y)`.
fn cell(
    connection: &duckdb::Connection,
    mapped: &str,
    (x, y): (u16, u16),
    most: i64,
) -> anyhow::Result<DealCell> {
    let mut query = connection.prepare(&format!(
        "WITH listed AS ( \
           SELECT *, count(*) OVER () AS every_deal FROM {mapped} \
           WHERE x = ? AND y = ? ORDER BY deal_date DESC, pnu, deal_amount_10k_krw DESC LIMIT {most}) \
         SELECT pnu, lat, lon, kind, strftime(deal_date, '%Y-%m-%d'), deal_amount_10k_krw, sold, price_10k_krw_per_m2, price_basis, every_deal \
         FROM (SELECT *, {} FROM listed) ORDER BY pnu, deal_date DESC, deal_amount_10k_krw DESC, kind",
        priced("kind = 'land'")
    ))?;
    let mut answer = DealCell::default();
    let mut rows = query.query(duckdb::params![x, y])?;
    while let Some(row) = rows.next()? {
        let pnu: String = row.get(0)?;
        let (parcels, deals) = (&mut answer.parcels, &mut answer.deals);
        if parcels.pnu.last() != Some(&pnu) {
            parcels.pnu.push(pnu);
            parcels.lat.push(row.get(1)?);
            parcels.lon.push(row.get(2)?);
            parcels.deal_count.push(0);
        }
        if let Some(count) = parcels.deal_count.last_mut() {
            *count += 1;
        }
        deals.kind.push(named(row, 3)?);
        deals.deal_date.push(row.get(4)?);
        deals.amount_10k_krw.push(row.get(5)?);
        deals.sold.push(named(row, 6)?);
        deals.price_10k_krw_per_m2.push(row.get(7)?);
        deals.price_basis.push(named(row, 8)?);
        // Only the deals whose whole lot number the source gives are written yet.
        deals.estimated.push(false);
        answer.left_out_deal_count = (row.get::<_, i64>(9)? - most).max(0);
    }
    Ok(answer)
}
