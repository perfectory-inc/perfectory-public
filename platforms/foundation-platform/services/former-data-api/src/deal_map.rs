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
        area_price, as_of, days, named, price_of, whole_by_building, AreaPrice, DealKind,
        PriceBasis, SoldPart, ZoneGroup,
    },
    places::{holds_column, with},
    refusal::Refusal,
    regions::Level,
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
    /// What sold whole, over its land; of land, the deals of `zone` alone.
    pub whole_price: AreaPrice,
    /// The zoning `whole_price` is of: the one with the most of them, for land of two zonings has no price in common. None
    /// but for land, and when no deal names a zoning.
    pub zone: Option<ZoneGroup>,
    /// What sold whole, over its building's area; of no deal of land.
    pub whole_price_by_building: AreaPrice,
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
    let zone = match kind {
        DealKind::Land => "d.zone",
        DealKind::Commercial | DealKind::Factory => "NULL::INTEGER",
    };
    answer.regions = connection
        .prepare(&format!(
            "WITH of_year AS (SELECT {code} AS code, {zone} AS zone, sold, price_10k_krw_per_m2, \
                                     deal_amount_10k_krw, building_area_m2, share_dealing_type \
                              FROM {deals} d {of_year}), \
                  sold(code, deals, units, unit_price, built, built_price) AS ( \
                    SELECT code, count(*), {}, {} FROM of_year GROUP BY 1), \
                  whole(code, zone, deals, price) AS ( \
                    SELECT code, zone, {} FROM of_year WHERE zone IS DISTINCT FROM {} GROUP BY 1, 2), \
                  most AS (SELECT * FROM whole WHERE deals > 0 \
                           QUALIFY row_number() OVER (PARTITION BY code ORDER BY deals DESC, zone) = 1), \
                  placed AS (SELECT {code} AS code, count(*) AS deals FROM {mapped} d {of_year} AND d.kind = '{deals}' GROUP BY 1) \
             SELECT s.code, r.name, r.lat, r.lon, s.deals, coalesce(w.deals, 0), w.price, w.zone, s.units, s.unit_price, \
                    coalesce(p.deals, 0), s.built, s.built_price \
             FROM sold s JOIN {regions} r ON r.code = rpad(s.code, 10, '0') LEFT JOIN placed p ON p.code = s.code \
             LEFT JOIN most w ON w.code = s.code ORDER BY s.code",
            price_of("unit"),
            whole_by_building(),
            price_of("whole"),
            ZoneGroup::Other.place()
        ))?
        .query_map([], |row| {
            Ok(RegionDeals {
                code: row.get(0)?,
                name: row.get(1)?,
                lat: row.get(2)?,
                lon: row.get(3)?,
                deal_count: row.get(4)?,
                whole_price: area_price(row, 5, PriceBasis::Land)?,
                zone: row.get::<_, Option<usize>>(7)?.map(ZoneGroup::at),
                unit_price: area_price(row, 8, PriceBasis::Building)?,
                placed_deal_count: row.get(10)?,
                whole_price_by_building: area_price(row, 11, PriceBasis::Building)?,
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
    /// Its place, for `/v1/places/{place_id}`; none until the deals' files are written with it.
    pub place_id: Vec<Option<String>>,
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
    // By all that is said of a deal: two that are still alike are the same line, whichever comes first.
    let told = "deal_amount_10k_krw DESC, kind, price_10k_krw_per_m2, sold, price_basis";
    // The service is deployed before the lane writes a file that says it.
    let place_id = if holds_column(connection, mapped, "place_id")? {
        "place_id"
    } else {
        "NULL::VARCHAR"
    };
    let mut query = connection.prepare(&format!(
        "SELECT pnu, lat, lon, kind, strftime(deal_date, '%Y-%m-%d'), deal_amount_10k_krw, sold, price_10k_krw_per_m2, price_basis, every_deal, {place_id} \
         FROM (SELECT *, count(*) OVER () AS every_deal FROM {mapped} \
               WHERE x = ? AND y = ? ORDER BY deal_date DESC, pnu, {told} LIMIT {most}) \
         ORDER BY pnu, deal_date DESC, {told}"
    ))?;
    let mut answer = DealCell::default();
    let mut rows = query.query(duckdb::params![x, y])?;
    while let Some(row) = rows.next()? {
        let pnu: String = row.get(0)?;
        let (parcels, deals) = (&mut answer.parcels, &mut answer.deals);
        if parcels.pnu.last() != Some(&pnu) {
            parcels.pnu.push(pnu);
            parcels.place_id.push(row.get(10)?);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Deals of one parcel, day and price that differ by their price per ㎡ alone.
    #[test]
    fn a_square_is_told_in_one_order_however_its_rows_lie() -> anyhow::Result<()> {
        let connection = duckdb::Connection::open_in_memory()?;
        for (name, order) in [("one", "ASC"), ("other", "DESC")] {
            connection.execute_batch(&format!(
                "CREATE TABLE {name} AS SELECT '9999910100100010000' AS pnu, 36.123::DOUBLE AS lat, 127.123::DOUBLE AS lon, \
                        'factory' AS kind, DATE '2099-06-01' AS deal_date, 100::BIGINT AS deal_amount_10k_krw, \
                        'unit' AS sold, n::DOUBLE AS price_10k_krw_per_m2, 'building' AS price_basis, \
                        1::USMALLINT AS x, 2::USMALLINT AS y FROM range(1, 9) AS t(n) ORDER BY n {order}"
            ))?;
        }
        for most in [3, 100] {
            let told = |mapped: &str| -> anyhow::Result<Vec<Option<f64>>> {
                Ok(cell(&connection, mapped, (1, 2), most)?
                    .deals
                    .price_10k_krw_per_m2)
            };
            let first = told("one")?;
            assert_eq!(first.first(), Some(&Some(1.0)));
            assert_eq!(first, told("other")?);
        }
        Ok(())
    }

    /// Two 동 of land: in one 녹지 sold more than 공업, in the other as much, and a deal without a zoning in both.
    #[test]
    fn land_is_priced_of_the_one_zoning_that_sold_most() -> anyhow::Result<()> {
        let connection = duckdb::Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE land AS \
               SELECT code AS legal_dong_code, DATE '2099-06-01' AS deal_date, (10 * price)::BIGINT AS deal_amount_10k_krw, \
                      NULL::DOUBLE AS building_area_m2, share::VARCHAR AS share_dealing_type, zone, \
                      CASE WHEN share IS NULL THEN 'whole' ELSE 'share' END AS sold, price::DOUBLE AS price_10k_krw_per_m2 \
               FROM (VALUES ('9999910100', 4, 3, NULL, 6), ('9999910100', 0, 90, NULL, 5), \
                            ('9999910100', 0, 90, '지분', 9), ('9999910100', 7, 500, NULL, 9), \
                            ('9999920100', 4, 3, NULL, 5), ('9999920100', 0, 90, NULL, 5), \
                            ('9999930100', 7, 500, NULL, 5)) \
                    AS t(code, zone, price, share, times), range(times); \
             CREATE TABLE mapped (kind VARCHAR, legal_dong_code VARCHAR, deal_date DATE); \
             CREATE TABLE moves (code VARCHAR, current_code VARCHAR, status VARCHAR); \
             CREATE TABLE regions AS SELECT code, code AS name, NULL::DOUBLE AS lat, NULL::DOUBLE AS lon \
               FROM (VALUES ('9999910100'), ('9999920100'), ('9999930100')) AS t(code);",
        )?;
        let tables = RegionTables {
            deals: "land",
            mapped: "mapped",
            regions: "regions",
            moves: "moves",
            moved_status: "current",
        };
        // 2099-06-30.
        let answer = by_region(
            &connection,
            &tables,
            (DealKind::Land, DealRegionLevel::LegalDong),
            47_297,
        )?;
        let found: Vec<_> = answer
            .regions
            .iter()
            .map(|region| {
                let price = &region.whole_price;
                let median = price.median_10k_krw_per_m2;
                (region.deal_count, region.zone, price.deal_count, median)
            })
            .collect();
        assert_eq!(
            found,
            [
                (29, Some(ZoneGroup::Green), 6, Some(3.0)),
                (10, Some(ZoneGroup::Industrial), 5, Some(90.0)),
                (5, None, 0, None),
            ],
            "every deal counts, and as many of two zonings are the first by their order"
        );
        Ok(())
    }
}
