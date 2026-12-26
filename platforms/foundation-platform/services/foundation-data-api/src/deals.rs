//! `GET /v1/deals?kind=` with `complex_ids=` or `legal_dong_code=`: what land, shops and offices, or factories sold for
//! in one 법정동 or in the 법정동 industrial complexes stand in: by year, by zoning, and deal by deal. Computed from the
//! copy when asked.
//!
//! Every standing deal of the 법정동 counts once, whether or not its parcel is known: the source masks most lot numbers,
//! and a screen of the parcels' own deals leaves those out. What was sold inside the complexes themselves is told beside
//! it (`complex_deals`).

use std::time::{SystemTime, UNIX_EPOCH};

use axum::{
    extract::{rejection::QueryRejection, Query, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{
    complex_deals::{inside, InsideDeals},
    deal_regions::{asked_for, codes_under, with_dongs, DealRegion},
    places::{with, with_copy},
    search::Refusal,
    AppState,
};

/// How many of the newest deals the answer lists when no year is asked for.
const RECENT: usize = 20;
/// The most deals of one year the answer lists.
const OF_A_YEAR: usize = 1_000;
/// The fewest deals a median is given of: under it one deal moves it too far.
const FEWEST_PRICED: usize = 5;
/// How many years back the prices by zoning are of.
const ZONE_YEARS: usize = 3;
/// Korea's clock, ahead of UTC.
const KST_SECONDS: u64 = 9 * 60 * 60;

/// The query: a kind, and one of the two places.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DealsParams {
    /// What was sold.
    pub kind: DealKind,
    /// Industrial complex ids separated by commas, at most 100: a complex's own and, for one drawn by its parts, its
    /// `part_complex_ids`.
    pub complex_ids: Option<String>,
    /// A 10-digit legal-dong code, the first ten digits of a parcel's PNU: one that moved is answered as the one it
    /// became, which `regions` says.
    pub legal_dong_code: Option<String>,
    /// The year whose contracts `deals` lists; without it, the newest ones.
    pub year: Option<i32>,
    /// The zoning `years`, `deals` and `inside` are of; without it, every one. `zones` is of every one either way.
    pub zone: Option<ZoneGroup>,
    /// The zoning as a parcel's document words it, for the `zone` it is of: one of the two, not both.
    pub land_use: Option<String>,
}

/// What was sold.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DealKind {
    /// Land alone.
    Land,
    /// A shop, an office or another building for business.
    Commercial,
    /// A factory or a warehouse.
    Factory,
}

impl DealKind {
    /// Its table in the copy, one of the contract's `deals_by_year.kinds`.
    #[must_use]
    pub const fn table(self) -> &'static str {
        match self {
            Self::Land => "land",
            Self::Commercial => "commercial",
            Self::Factory => "factory",
        }
    }
}

/// The deals of the 법정동, the cancelled ones left out. They are the 법정동's and not a complex's or a parcel's, but
/// for `inside`: the source masks a deal's lot number.
///
/// No `regions`: no boundary, official source or deal inside says which 법정동 the complexes are in, or the code
/// asked for is none, now or before. `regions` and no `years`: no deal was reported there.
#[derive(Debug, Serialize, ToSchema)]
pub struct DealsResponse {
    /// The kind asked for.
    pub kind: DealKind,
    /// The 법정동 the figures are of: with a boundary, the one with the most of its parcels first, else in the order the
    /// complexes' official address says them; then those only the deals `inside` are in.
    pub regions: Vec<DealRegion>,
    /// The complexes are in more than `regions`: the official words name another town, or a part of theirs, and no 법정동
    /// of it. False with no `regions`.
    pub regions_partial: bool,
    /// The zoning `years`, `deals` and `inside` are of, as asked for by `zone` or `land_use`; none when they are of every one.
    pub zone: Option<ZoneGroup>,
    /// The day of the newest contract of this kind held, anywhere in the country: how far the figures go. A deal is
    /// reported up to 30 days after its contract, so the last days are not whole. None with no `regions`,
    /// or when it is over a year old.
    pub as_of: Option<String>,
    /// By year, the oldest first; a year without a deal is left out, and the last is still going on.
    pub years: Vec<YearDeals>,
    /// The last three years by the land's zoning, whichever `zone` is asked for.
    pub zones: ZoneDeals,
    /// The deals of the year asked for, at most 1,000, or the newest 20: the newest first.
    pub deals: Vec<Deal>,
    /// The deals inside the complexes themselves. None for a 법정동, or when no complex asked for has a boundary; none
    /// too until the parcels' deals have been gathered once.
    pub inside: Option<InsideDeals>,
}

/// The deals of one year.
#[derive(Debug, Serialize, ToSchema)]
pub struct YearDeals {
    /// The year of the contracts.
    pub year: i32,
    /// How many deals.
    pub deal_count: i64,
    /// What sold whole, over its land.
    pub whole_price: AreaPrice,
    /// The same deals over their building's area; of no deal of land.
    pub whole_price_by_building: AreaPrice,
    /// What sold by the unit, over the unit's own area.
    pub unit_price: AreaPrice,
    /// Over land area whatever was sold: `whole_price` is read instead.
    pub land_price: AreaPrice,
    /// Over building area, whole buildings and units together: `unit_price` is read instead.
    pub building_price: AreaPrice,
}

/// What a square metre sold for.
#[derive(Debug, Serialize, ToSchema)]
pub struct AreaPrice {
    /// The area it is over.
    pub basis: PriceBasis,
    /// How many deals it is worked out from: those that give the area and are not of a share.
    pub deal_count: i64,
    /// Their median in 10,000 KRW; none under five deals.
    pub median_10k_krw_per_m2: Option<f64>,
}

/// Deals by the zoning their report gives the land.
#[derive(Debug, Default, Serialize, ToSchema)]
pub struct ZoneDeals {
    /// The first day of the contracts counted.
    pub from: String,
    /// The last.
    pub to: String,
    /// Each zoning with a deal, in the order of `ZoneGroup`.
    pub groups: Vec<ZoneGroupDeals>,
}

/// The deals of one group of zoning.
#[derive(Debug, Serialize, ToSchema)]
pub struct ZoneGroupDeals {
    /// The group.
    pub zone: ZoneGroup,
    /// How many deals.
    pub deal_count: i64,
    /// What sold whole, over its land.
    pub whole_price: AreaPrice,
    /// What sold by the unit, over the unit's own area.
    pub unit_price: AreaPrice,
    /// Over land area whatever was sold: `whole_price` is read instead.
    pub land_price: AreaPrice,
}

/// What of a parcel a deal sold.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SoldPart {
    /// All of it: the land, and its building if it has one (일반).
    Whole,
    /// A unit of its building (집합).
    Unit,
    /// A share of the whole or of a unit (지분).
    Share,
    /// The source does not say which.
    Unknown,
}

/// The area a price is over.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PriceBasis {
    /// The land's: of what sold whole.
    Land,
    /// The building's: of a unit, whose deal gives no land.
    Building,
}

/// What a deal sold, its price of a square metre and that price's basis, as SQL columns over a deal: `price_basis`,
/// `sold` and `price_10k_krw_per_m2`. `land` says whether the deal is of land alone, as SQL.
#[must_use]
pub fn priced(land: &str) -> String {
    include_str!("../../../config/deal-price.sql").replace("@land@", land)
}

/// The count and the median of the [`priced`] deals that sold `sold`, as SQL: [`area_price`] reads them.
#[must_use]
pub fn price_of(sold: &str) -> String {
    let counted = format!("FILTER (WHERE sold = '{sold}' AND price_10k_krw_per_m2 IS NOT NULL)");
    format!(
        "count(*) {counted}, CASE WHEN count(*) {counted} >= {FEWEST_PRICED} \
           THEN round(quantile_cont(price_10k_krw_per_m2, 0.5) {counted}, 1) END"
    )
}

/// The value named in `column` of `row`.
pub fn named<T: serde::de::DeserializeOwned>(
    row: &duckdb::Row<'_>,
    column: usize,
) -> duckdb::Result<T> {
    let name: Option<String> = row.get(column)?;
    serde_json::from_value(name.into()).map_err(|error| {
        duckdb::Error::FromSqlConversionFailure(column, duckdb::types::Type::Text, Box::new(error))
    })
}

/// The zonings that are priced alike, as one.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZoneGroup {
    /// 전용공업, 일반공업, 준공업.
    Industrial,
    /// 계획관리.
    PlannedManagement,
    /// 생산관리, 보전관리, and 관리 before it was divided.
    OtherManagement,
    /// 농림, 자연환경보전.
    AgricultureForestryNature,
    /// 자연녹지, 생산녹지, 보전녹지, 개발제한구역.
    Green,
    /// 전용주거, 일반주거, 준주거.
    Residential,
    /// 중심상업, 일반상업, 근린상업, 유통상업.
    Commercial,
    /// No zoning given, or another word.
    Other,
}

impl ZoneGroup {
    /// Each group with the words a deal's zoning has to be of it: the first that fits, in the order they are shown.
    const WORDS: [(Self, &'static [&'static str]); 7] = [
        (Self::Industrial, &["공업"]),
        (Self::PlannedManagement, &["계획관리"]),
        (Self::OtherManagement, &["관리"]),
        (Self::AgricultureForestryNature, &["농림", "자연환경보전"]),
        (Self::Green, &["녹지", "개발제한"]),
        (Self::Residential, &["주거"]),
        (Self::Commercial, &["상업"]),
    ];

    /// The group whose [`Self::place`] is `place`.
    #[must_use]
    pub fn at(place: usize) -> Self {
        Self::WORDS
            .get(place)
            .map_or(Self::Other, |(zone, _)| *zone)
    }

    /// Its place in [`Self::WORDS`]; past the last for [`Self::Other`].
    #[must_use]
    pub fn place(self) -> usize {
        let mut groups = Self::WORDS.iter();
        groups
            .position(|(zone, _)| *zone == self)
            .unwrap_or(Self::WORDS.len())
    }

    /// The group of a zoning worded `land_use`.
    fn of(land_use: &str) -> Self {
        Self::WORDS
            .iter()
            .find(|(_, words)| words.iter().any(|word| land_use.contains(word)))
            .map_or(Self::Other, |(zone, _)| *zone)
    }

    /// Whether a deal is of `zone`, as SQL over its `zone` ([`Self::sql`]); every deal is without one.
    #[must_use]
    pub fn kept(zone: Option<Self>) -> String {
        zone.map_or_else(
            || "true".to_owned(),
            |zone| format!("zone = {}", zone.place()),
        )
    }

    /// The [`Self::place`] of a deal's [`Self::of`], as SQL over its `land_use`.
    #[must_use]
    pub fn sql() -> String {
        let of_group = Self::WORDS.iter().enumerate().map(|(at, (_, words))| {
            let has = words
                .iter()
                .map(|word| format!("contains(land_use, '{word}')"))
                .collect::<Vec<_>>()
                .join(" OR ");
            format!("WHEN {has} THEN {at}")
        });
        format!(
            "CASE {} ELSE {} END",
            of_group.collect::<Vec<_>>().join(" "),
            Self::WORDS.len()
        )
    }
}

/// A deal as its source gives it.
#[derive(Debug, Serialize, ToSchema)]
pub struct Deal {
    /// The contract's date.
    pub deal_date: String,
    /// The 법정동 it is in, by the code in force.
    pub legal_dong_code: String,
    /// The lot number, masked by the source.
    pub jibun_raw: Option<String>,
    /// The price in 10,000 KRW.
    pub deal_amount_10k_krw: i64,
    /// The land's area; none for a unit of a building.
    pub land_area_m2: Option<f64>,
    /// The building's area; none for land.
    pub building_area_m2: Option<f64>,
    /// `일반` or `집합`.
    pub building_type: Option<String>,
    /// The building's use.
    pub building_use: Option<String>,
    /// The land's zoning.
    pub land_use: Option<String>,
    /// The land's category (지목).
    pub jimok: Option<String>,
    /// The year it was built.
    pub build_year: Option<i32>,
    /// The floor.
    pub floor: Option<String>,
    /// `지분` when a share was sold.
    pub share_dealing_type: Option<String>,
    /// What of the parcel was sold.
    pub sold: SoldPart,
    /// The price over the area `price_basis` names; none when the deal does not give it.
    pub price_10k_krw_per_m2: Option<f64>,
    /// The area the price is over; none when the source does not say what was sold.
    pub price_basis: Option<PriceBasis>,
}

/// What land, shops and offices, or factories sold for in one 법정동 or in those industrial complexes stand in.
///
/// # Errors
/// No kind, neither or both places asked for, no id, too many, not a code, or a zoning asked for twice (400), or a
/// copy is missing or did not answer (503).
#[utoipa::path(
    get,
    path = "/v1/deals",
    security(()),
    params(DealsParams),
    responses(
        (status = 200, description = "The deals of the 법정동; no `regions` when it is not known, no `years` when no deal was reported", body = DealsResponse),
        (status = 400, description = "Not a kind with one of 1 to 100 complex ids separated by commas and a 10-digit legal-dong code, or both a zone and a land_use"),
        (status = 503, description = "The registry copy or the deals' files are missing or did not answer")
    )
)]
pub async fn deals(
    State(state): State<AppState>,
    params: Result<Query<DealsParams>, QueryRejection>,
) -> Result<Json<DealsResponse>, Refusal> {
    let Query(params) =
        params.map_err(|refused| Refusal(StatusCode::BAD_REQUEST, refused.body_text()))?;
    let (kind, year) = (params.kind, params.year);
    let zone = match (params.zone, params.land_use) {
        (Some(_), Some(_)) => {
            return Err(Refusal(
                StatusCode::BAD_REQUEST,
                "ask by zone or by land_use, not both".to_owned(),
            ))
        }
        (zone, land_use) => zone.or_else(|| land_use.as_deref().map(ZoneGroup::of)),
    };
    let complex_ids = params.complex_ids.clone();
    let asked = asked_for(params.complex_ids, params.legal_dong_code)?;
    let inside = match (complex_ids, state.copy.now()) {
        (Some(ids), Some(registry)) if state.deal_years.now().is_some() => {
            with(&state, &state.deal_years, move |state, connection| {
                let edges = registry.table(&state.complex_table);
                inside(
                    connection,
                    [&state.placed_table, &edges],
                    kind.table(),
                    &ids,
                    (year, zone),
                )
            })
            .await?
        }
        _ => None,
    };
    let (inside, dongs) = inside.unzip();
    let (regions, regions_partial) = asked.regions(&state).await?;
    let regions = match dongs {
        Some(dongs) => {
            with_copy(&state, move |state, connection| {
                with_dongs(connection, &state.regions.table, regions, &dongs)
            })
            .await?
        }
        None => regions,
    };
    // A missing file refuses, as an empty answer would say no deal was reported.
    let found = if regions.is_empty() {
        Found::default()
    } else {
        let under = regions
            .iter()
            .map(|region| region.legal_dong_code.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let codes = with_copy(&state, move |state, connection| {
            let regions = &state.regions;
            codes_of(
                connection,
                &regions.moves_table,
                &regions.current_status,
                &under,
            )
        })
        .await?;
        let today = days(SystemTime::now());
        with(&state, &state.deal_years, move |_, connection| {
            find(connection, kind.table(), &codes, (year, zone), today)
        })
        .await?
    };
    Ok(Json(DealsResponse {
        kind,
        regions,
        regions_partial,
        zone,
        as_of: found.as_of,
        years: found.years,
        zones: found.zones,
        deals: found.deals,
        inside,
    }))
}

/// The day of `at` in Korea, in days since 1970-01-01.
pub fn days(at: SystemTime) -> u64 {
    let since = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    (since + KST_SECONDS) / (24 * 60 * 60)
}

/// The codes the deals of the 법정동 `under` (separated by commas) were reported under, each once and with the code in
/// force: theirs, and those `moves` says became one of them. A code that moved away is not theirs, whoever's it was.
fn codes_of(
    connection: &duckdb::Connection,
    moves: &str,
    moved_status: &str,
    under: &str,
) -> anyhow::Result<Vec<(String, String)>> {
    Ok(connection
        .prepare(&format!(
            "WITH asked AS (SELECT DISTINCT unnest(string_split($1, ',')) AS code), \
                  moves AS (SELECT code, current_code FROM {moves} WHERE status = '{moved_status}') \
             SELECT code, code FROM asked WHERE code NOT IN (SELECT code FROM moves) \
             UNION ALL SELECT m.code, m.current_code FROM moves m JOIN asked ON asked.code = m.current_code"
        ))?
        .query_map([codes_under(under)], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?)
}

/// What the answer says of the deals.
#[derive(Default)]
struct Found {
    as_of: Option<String>,
    years: Vec<YearDeals>,
    zones: ZoneDeals,
    deals: Vec<Deal>,
}

/// Whether a deal is of a share, as SQL.
const A_SHARE: &str = "share_dealing_type IS NOT DISTINCT FROM '지분'";

/// The count of the deals a price over `area` is worked out from, and their median, as SQL.
fn price_over(area: &str) -> String {
    let priced = format!("{area} > 0 AND NOT ({A_SHARE})");
    format!(
        "count(*) FILTER (WHERE {priced}), \
         CASE WHEN count(*) FILTER (WHERE {priced}) >= {FEWEST_PRICED} \
           THEN round(quantile_cont(deal_amount_10k_krw / {area}, 0.5) FILTER (WHERE {priced}), 1) END"
    )
}

/// The count and the median of the [`priced`] deals that sold whole over their building's area, as SQL: [`area_price`]
/// reads them.
#[must_use]
pub fn whole_by_building() -> String {
    price_over("CASE WHEN sold = 'whole' THEN building_area_m2 END")
}

/// The price over `basis` at `column` of `row` and the one after it.
pub fn area_price(
    row: &duckdb::Row<'_>,
    column: usize,
    basis: PriceBasis,
) -> duckdb::Result<AreaPrice> {
    Ok(AreaPrice {
        basis,
        deal_count: row.get(column)?,
        median_10k_krw_per_m2: row.get(column + 1)?,
    })
}

/// The deals of `table` reported under `codes` (each with the one in force): by year, by zoning in the years before the
/// day `today`, and those of the year `listed` names or the newest. With a zoning in `listed`, the years and the deals
/// are of it alone.
///
/// # Errors
/// The deals' copy cannot be read.
fn find(
    connection: &duckdb::Connection,
    table: &str,
    codes: &[(String, String)],
    (year, zone): (Option<i32>, Option<ZoneGroup>),
    today: u64,
) -> anyhow::Result<Found> {
    let codes = codes
        .iter()
        .map(|(reported, code)| format!("('{reported}', '{code}')"))
        .collect::<Vec<_>>()
        .join(", ");
    let of_zone = ZoneGroup::kept(zone);
    // Read from the files once, for the three questions.
    connection.execute_batch(&format!(
        "CREATE TEMP TABLE asked AS \
           SELECT c.code, {} AS zone, d.* EXCLUDE (legal_dong_code), {} \
           FROM {table} d JOIN (VALUES {codes}) c(reported, code) ON d.legal_dong_code = c.reported;",
        ZoneGroup::sql(),
        priced(&format!("'{table}' = 'land'"))
    ))?;
    Ok(Found {
        as_of: as_of(connection, table, today)?,
        years: years_of(connection, &of_zone)?,
        zones: zones_of(connection, today)?,
        deals: deals_of(connection, year, &of_zone)?,
    })
}

/// The day of the newest contract of `table`, to the day `today`. Not when the file was written or its rows came in: both
/// move while no newer deal is collected. Of the last year, so a request reads one or two years' files for it.
pub fn as_of(
    connection: &duckdb::Connection,
    table: &str,
    today: u64,
) -> anyhow::Result<Option<String>> {
    Ok(connection.query_row(
        &format!(
            "SELECT strftime(max(deal_date), '%Y-%m-%d') FROM {table} \
             WHERE deal_date BETWEEN DATE '1970-01-01' + {today} - 365 AND DATE '1970-01-01' + {today}"
        ),
        [],
        |row| row.get(0),
    )?)
}

/// The `asked` deals `of_zone` keeps, by year.
pub fn years_of(connection: &duckdb::Connection, of_zone: &str) -> anyhow::Result<Vec<YearDeals>> {
    Ok(connection
        .prepare(&format!(
            "SELECT CAST(year(deal_date) AS INTEGER) AS y, count(*), {}, {}, {}, {}, {} FROM asked \
             WHERE {of_zone} GROUP BY y ORDER BY y",
            price_of("whole"),
            price_of("unit"),
            price_over("land_area_m2"),
            price_over("building_area_m2"),
            whole_by_building()
        ))?
        .query_map([], |row| {
            Ok(YearDeals {
                year: row.get(0)?,
                deal_count: row.get(1)?,
                whole_price: area_price(row, 2, PriceBasis::Land)?,
                unit_price: area_price(row, 4, PriceBasis::Building)?,
                land_price: area_price(row, 6, PriceBasis::Land)?,
                building_price: area_price(row, 8, PriceBasis::Building)?,
                whole_price_by_building: area_price(row, 10, PriceBasis::Building)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}

/// The `asked` deals of the last [`ZONE_YEARS`] years to the day `today`, by zoning.
fn zones_of(connection: &duckdb::Connection, today: u64) -> anyhow::Result<ZoneDeals> {
    let to = format!("DATE '1970-01-01' + {today}");
    let (from, to): (String, String) = connection.query_row(
        &format!(
            "SELECT strftime({to} - INTERVAL {ZONE_YEARS} YEAR + INTERVAL 1 DAY, '%Y-%m-%d'), \
                    strftime({to}, '%Y-%m-%d')"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let groups = connection
        .prepare(&format!(
            "SELECT zone, count(*), {}, {}, {} FROM asked \
             WHERE deal_date BETWEEN CAST(? AS DATE) AND CAST(? AS DATE) GROUP BY zone ORDER BY zone",
            price_of("whole"),
            price_of("unit"),
            price_over("land_area_m2")
        ))?
        .query_map([&from, &to], |row| {
            Ok(ZoneGroupDeals {
                zone: ZoneGroup::at(row.get(0)?),
                deal_count: row.get(1)?,
                whole_price: area_price(row, 2, PriceBasis::Land)?,
                unit_price: area_price(row, 4, PriceBasis::Building)?,
                land_price: area_price(row, 6, PriceBasis::Land)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(ZoneDeals { from, to, groups })
}

/// The `asked` deals `of_zone` keeps, those of `year` or the newest ones.
pub fn deals_of(
    connection: &duckdb::Connection,
    year: Option<i32>,
    of_zone: &str,
) -> anyhow::Result<Vec<Deal>> {
    let (of_year, most) = year.map_or_else(
        || (String::new(), RECENT),
        |year| (format!("AND year(deal_date) = {year}"), OF_A_YEAR),
    );
    Ok(connection
        .prepare(&format!(
            "SELECT strftime(deal_date, '%Y-%m-%d'), code, jibun_raw, deal_amount_10k_krw, land_area_m2, \
                    building_area_m2, building_type, building_use, land_use, jimok, build_year, floor, \
                    share_dealing_type, sold, price_10k_krw_per_m2, price_basis \
             FROM asked WHERE {of_zone} {of_year} ORDER BY deal_date DESC, code, rowid LIMIT {most}"
        ))?
        .query_map([], |row| {
            Ok(Deal {
                deal_date: row.get(0)?,
                legal_dong_code: row.get(1)?,
                jibun_raw: row.get(2)?,
                deal_amount_10k_krw: row.get(3)?,
                land_area_m2: row.get(4)?,
                building_area_m2: row.get(5)?,
                building_type: row.get(6)?,
                building_use: row.get(7)?,
                land_use: row.get(8)?,
                jimok: row.get(9)?,
                build_year: row.get(10)?,
                floor: row.get(11)?,
                share_dealing_type: row.get(12)?,
                sold: named(row, 13)?,
                price_10k_krw_per_m2: row.get(14)?,
                price_basis: named(row, 15)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2099-06-30.
    const TODAY: u64 = 47_297;

    /// A copy of land deals: `rows` are a code, a date, a price, an area, a zoning and whether it is of a share.
    fn land(rows: &str) -> anyhow::Result<duckdb::Connection> {
        let connection = duckdb::Connection::open_in_memory()?;
        connection.execute_batch(&format!(
            "CREATE TABLE land AS SELECT code AS legal_dong_code, CAST(sold AS DATE) AS deal_date, \
                price::BIGINT AS deal_amount_10k_krw, area::DOUBLE AS land_area_m2, NULL::DOUBLE AS building_area_m2, \
                NULL::VARCHAR AS building_type, NULL::VARCHAR AS building_use, zone::VARCHAR AS land_use, \
                '대' AS jimok, NULL::INTEGER AS build_year, NULL::VARCHAR AS floor, '9*' AS jibun_raw, \
                share::VARCHAR AS share_dealing_type \
             FROM (VALUES {rows}) AS t(code, sold, price, area, zone, share);"
        ))?;
        Ok(connection)
    }

    fn one(code: &str) -> Vec<(String, String)> {
        vec![(code.to_owned(), code.to_owned())]
    }

    #[test]
    fn a_day_begins_at_midnight_in_korea() {
        let at = |seconds| UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        assert_eq!(days(at(0)), 0);
        assert_eq!(days(at(15 * 60 * 60 - 1)), 0);
        assert_eq!(days(at(15 * 60 * 60)), 1);
    }

    #[test]
    fn a_deal_is_priced_over_what_it_sold() -> anyhow::Result<()> {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../../../config/deal-price-cases.json"))?;
        let connection = duckdb::Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE deals (kind VARCHAR, building_type VARCHAR, share_dealing_type VARCHAR, \
                deal_amount_10k_krw BIGINT, land_area_m2 DOUBLE, building_area_m2 DOUBLE);",
        )?;
        for case in cases["cases"].as_array().into_iter().flatten() {
            let word = |name: &str| case[name].as_str();
            connection.execute("DELETE FROM deals", [])?;
            connection.execute(
                "INSERT INTO deals VALUES (?, ?, ?, ?, ?, ?)",
                duckdb::params![
                    word("kind"),
                    word("building_type"),
                    word("share_dealing_type"),
                    case["deal_amount_10k_krw"].as_i64(),
                    case["land_area_m2"].as_f64(),
                    case["building_area_m2"].as_f64()
                ],
            )?;
            let found: (Option<String>, Option<String>, Option<f64>) = connection.query_row(
                &format!(
                    "SELECT sold, price_basis, price_10k_krw_per_m2 FROM (SELECT {} FROM deals)",
                    priced("kind = 'land'")
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            assert_eq!(
                (found.0.as_deref(), found.1.as_deref(), found.2),
                (
                    word("sold"),
                    word("price_basis"),
                    case["price_10k_krw_per_m2"].as_f64()
                ),
                "{}",
                case["case"]
            );
        }
        Ok(())
    }

    #[test]
    fn a_median_is_of_five_whole_deals_or_not_given() -> anyhow::Result<()> {
        let connection = land(
            "('9999910101', '2099-01-01', 100, 10, '계획관리지역', NULL), \
             ('9999910101', '2099-01-02', 200, 10, '계획관리지역', NULL), \
             ('9999910101', '2099-01-03', 300, 10, '계획관리지역', NULL), \
             ('9999910101', '2099-01-04', 400, 10, '계획관리지역', NULL), \
             ('9999910101', '2099-01-05', 9000, 10, '계획관리지역', '지분'), \
             ('9999910101', '2099-01-06', 500, NULL, '계획관리지역', NULL)",
        )?;
        let four = find(&connection, "land", &one("9999910101"), (None, None), TODAY)?;
        let price = &four.years[0].land_price;
        assert_eq!(four.years[0].deal_count, 6, "every deal is counted");
        assert_eq!((price.deal_count, price.median_10k_krw_per_m2), (4, None));

        connection.execute_batch(
            "DROP TABLE asked; \
             INSERT INTO land BY NAME SELECT * REPLACE (NULL AS share_dealing_type) FROM land WHERE share_dealing_type = '지분';",
        )?;
        let five = find(&connection, "land", &one("9999910101"), (None, None), TODAY)?;
        let price = &five.years[0].land_price;
        assert_eq!(
            (price.deal_count, price.median_10k_krw_per_m2),
            (5, Some(30.0))
        );
        let zone = &five.zones.groups[0];
        assert_eq!(
            (zone.deal_count, zone.land_price.median_10k_krw_per_m2),
            (7, Some(30.0))
        );
        Ok(())
    }

    #[test]
    fn the_zonings_are_seven_groups_of_three_years_the_industrial_first() -> anyhow::Result<()> {
        let zones = [
            ("일반상업지역", ZoneGroup::Commercial),
            ("준주거지역", ZoneGroup::Residential),
            ("개발제한구역", ZoneGroup::Green),
            ("자연녹지지역", ZoneGroup::Green),
            ("자연환경보전지역", ZoneGroup::AgricultureForestryNature),
            ("농림지역", ZoneGroup::AgricultureForestryNature),
            ("보전관리지역", ZoneGroup::OtherManagement),
            ("관리지역", ZoneGroup::OtherManagement),
            ("계획관리지역", ZoneGroup::PlannedManagement),
            ("준공업지역", ZoneGroup::Industrial),
        ];
        let mut rows: Vec<String> = zones
            .iter()
            .map(|(zone, _)| format!("('9999910101', '2099-06-30', 100, 10, '{zone}', NULL)"))
            .collect();
        // A parcel's words and a deal's are read by the one rule.
        for (land_use, zone) in zones {
            assert_eq!(ZoneGroup::of(land_use), zone, "{land_use}");
        }
        assert_eq!(ZoneGroup::of("미지정"), ZoneGroup::Other);
        rows.extend([
            "('9999910101', '2096-07-01', 100, 10, NULL, NULL)".to_owned(),
            "('9999910101', '2096-06-30', 100, 10, '일반공업지역', NULL)".to_owned(),
        ]);
        let connection = land(&rows.join(", "))?;
        let answer = find(&connection, "land", &one("9999910101"), (None, None), TODAY)?.zones;
        assert_eq!(
            (answer.from.as_str(), answer.to.as_str()),
            ("2096-07-01", "2099-06-30")
        );
        let groups: Vec<(ZoneGroup, i64)> = answer
            .groups
            .iter()
            .map(|group| (group.zone, group.deal_count))
            .collect();
        assert_eq!(
            groups,
            [
                (ZoneGroup::Industrial, 1),
                (ZoneGroup::PlannedManagement, 1),
                (ZoneGroup::OtherManagement, 2),
                (ZoneGroup::AgricultureForestryNature, 2),
                (ZoneGroup::Green, 2),
                (ZoneGroup::Residential, 1),
                (ZoneGroup::Commercial, 1),
                (ZoneGroup::Other, 1),
            ]
        );
        Ok(())
    }

    #[test]
    fn a_zoning_asked_for_narrows_the_years_and_the_deals_but_not_the_zonings() -> anyhow::Result<()>
    {
        let connection = land(
            "('9999910101', '2098-01-01', 1, 10, '일반공업지역', NULL), \
             ('9999910101', '2099-01-01', 2, 10, '준공업지역', NULL), \
             ('9999910101', '2099-01-02', 3, 10, '계획관리지역', NULL), \
             ('9999910101', '2099-01-03', 4, 10, NULL, NULL)",
        )?;
        let mut answers = Vec::new();
        for listed in [
            (None, Some(ZoneGroup::Industrial)),
            (Some(2099), Some(ZoneGroup::Industrial)),
            (None, Some(ZoneGroup::Other)),
            (None, Some(ZoneGroup::Green)),
        ] {
            let found = find(&connection, "land", &one("9999910101"), listed, TODAY)?;
            connection.execute_batch("DROP TABLE asked;")?;
            assert_eq!(found.zones.groups.len(), 3);
            let years: Vec<(i32, i64)> = found
                .years
                .iter()
                .map(|year| (year.year, year.deal_count))
                .collect();
            let deals: Vec<i64> = found
                .deals
                .iter()
                .map(|deal| deal.deal_amount_10k_krw)
                .collect();
            answers.push((years, deals));
        }
        assert_eq!(
            answers,
            [
                (vec![(2098, 1), (2099, 1)], vec![2, 1]),
                (vec![(2098, 1), (2099, 1)], vec![2]),
                (vec![(2099, 1)], vec![4]),
                (vec![], vec![]),
            ]
        );
        Ok(())
    }

    #[test]
    fn the_figures_go_as_far_as_the_newest_contract_held_of_any_dong() -> anyhow::Result<()> {
        let connection = land(
            "('9999910101', '2099-01-01', 1, 10, NULL, NULL), \
             ('9999920101', '2099-06-29', 2, 10, NULL, NULL), \
             ('9999920101', '2099-07-01', 3, 10, NULL, NULL)",
        )?;
        let asked = |today| -> anyhow::Result<Option<String>> {
            let found = find(&connection, "land", &one("9999910101"), (None, None), today)?;
            connection.execute_batch("DROP TABLE asked;")?;
            Ok(found.as_of)
        };
        assert_eq!(
            asked(TODAY)?.as_deref(),
            Some("2099-06-29"),
            "not a day to come"
        );
        assert_eq!(asked(TODAY + 400)?, None);
        Ok(())
    }

    /// A deal is once in its 법정동, under whichever code it was reported, however the 법정동 is asked for.
    #[test]
    fn a_deal_is_counted_once_by_the_code_in_force() -> anyhow::Result<()> {
        let connection = land(
            "('9999910101', '2099-01-01', 1, 10, NULL, NULL), \
             ('9999920102', '2099-01-02', 2, 10, NULL, NULL), \
             ('9999910103', '2099-01-03', 3, 10, NULL, NULL), \
             ('9999930100', '2099-01-04', 4, 10, NULL, NULL)",
        )?;
        connection.execute_batch(
            "CREATE TABLE moves AS SELECT * FROM (VALUES \
               ('9999920102', '9999910102', 'current'), ('9999910103', '9999940100', 'current'), \
               ('9999930100', NULL, 'split')) AS t(code, current_code, status);",
        )?;
        // The 면 whole and one of its 리: asked for twice.
        let codes = codes_of(&connection, "moves", "current", "9999910100,9999910102")?;
        let answer = find(&connection, "land", &codes, (Some(2099), None), TODAY)?;
        let listed: Vec<(&str, i64)> = answer
            .deals
            .iter()
            .map(|deal| (deal.legal_dong_code.as_str(), deal.deal_amount_10k_krw))
            .collect();
        assert_eq!(listed, [("9999910102", 2), ("9999910101", 1)]);
        assert_eq!(answer.years[0].deal_count, 2);
        connection.execute_batch("DROP TABLE asked;")?;
        let before = find(&connection, "land", &codes, (Some(2098), None), TODAY)?;
        assert!(before.deals.is_empty());
        assert_eq!(before.years[0].deal_count, 2, "the years are all of them");
        Ok(())
    }
}
