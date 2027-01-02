//! What land, shops and offices, and factories sold for: the figures of an answer and the one way they are worked out.
//!
//! The service works them out of a 법정동's deals when asked, the lane of every region's beforehand.

use std::collections::BTreeMap;

use chrono::{Datelike as _, Days, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[cfg(test)]
mod tests;

/// The fewest deals a median is given of: under it one deal moves it too far.
const FEWEST_PRICED: usize = 5;
/// The most deals one square lists.
pub const OF_A_CELL: i64 = 20_000;
/// How many months back the prices by zoning are of.
const ZONE_MONTHS: Months = Months::new(36);

/// What was sold.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DealKind {
    /// Land alone.
    Land,
    /// A shop, an office or another building for business.
    Commercial,
    /// A factory or a warehouse.
    Factory,
}

/// The zonings that are priced alike, as one.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize, ToSchema)]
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

/// What of a parcel a deal sold.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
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
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PriceBasis {
    /// The land's: of what sold whole.
    Land,
    /// The building's: of a unit, whose deal gives no land.
    Building,
}

/// What a square metre sold for.
#[derive(Debug, PartialEq, Serialize, ToSchema)]
pub struct AreaPrice {
    /// The area it is over.
    pub basis: PriceBasis,
    /// How many deals it is worked out from: those that give the area and are not of a share.
    pub deal_count: i64,
    /// Their median in 10,000 KRW; none under five deals.
    pub median_10k_krw_per_m2: Option<f64>,
}

/// The deals of one year.
#[derive(Debug, PartialEq, Serialize, ToSchema)]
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
}

/// Deals by the zoning their report gives the land.
#[derive(Debug, Default, PartialEq, Serialize, ToSchema)]
pub struct ZoneDeals {
    /// The first day of the contracts counted.
    pub from: String,
    /// The last.
    pub to: String,
    /// Each zoning with a deal, in the order of `ZoneGroup`.
    pub groups: Vec<ZoneGroupDeals>,
}

/// The deals of one group of zoning.
#[derive(Debug, PartialEq, Serialize, ToSchema)]
pub struct ZoneGroupDeals {
    /// The group.
    pub zone: ZoneGroup,
    /// How many deals.
    pub deal_count: i64,
    /// What sold whole, over its land.
    pub whole_price: AreaPrice,
    /// What sold by the unit, over the unit's own area.
    pub unit_price: AreaPrice,
}

/// The regions the deals are counted by.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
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

/// The deals on the parcels of one square of the map, each list a column.
///
/// The first `deal_count` of `deals` are of the first parcel, the next of the second, and so on.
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

/// What the figures are worked out of, of one deal.
#[derive(Clone, Debug)]
pub struct SoldDeal {
    /// The contract's day.
    pub day: NaiveDate,
    /// The group of its zoning.
    pub zone: ZoneGroup,
    /// What of the parcel was sold.
    pub sold: SoldPart,
    /// The price of a square metre, over the land of what sold whole and over a unit's own area.
    pub price_10k_krw_per_m2: Option<f64>,
    /// The price over the building's area, where the deal gives one.
    pub price_10k_krw_per_building_m2: Option<f64>,
}

impl DealKind {
    /// Every kind.
    pub const ALL: [Self; 3] = [Self::Land, Self::Commercial, Self::Factory];

    /// Its name in a question and an answer.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Land => "land",
            Self::Commercial => "commercial",
            Self::Factory => "factory",
        }
    }

    /// The official source of its deals.
    #[must_use]
    pub const fn source(self) -> &'static str {
        match self {
            Self::Land => "토지 매매 실거래가",
            Self::Commercial => "상업업무용 부동산 매매 실거래가",
            Self::Factory => "공장 및 창고 등 부동산 매매 실거래가",
        }
    }

    /// Its letter in the keys of the deals' files.
    #[must_use]
    pub const fn letter(self) -> char {
        match self {
            Self::Land => 'l',
            Self::Commercial => 'c',
            Self::Factory => 'f',
        }
    }
}

impl SoldPart {
    /// The one called `name`.
    #[must_use]
    pub fn of(name: &str) -> Self {
        match name {
            "whole" => Self::Whole,
            "unit" => Self::Unit,
            "share" => Self::Share,
            _ => Self::Unknown,
        }
    }
}

impl DealRegionLevel {
    /// Both.
    pub const ALL: [Self; 2] = [Self::Sigungu, Self::LegalDong];

    /// Its name in a question and an answer.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sigungu => "sigungu",
            Self::LegalDong => "legal_dong",
        }
    }

    /// How many digits the codes of its regions have.
    #[must_use]
    pub const fn digits(self) -> usize {
        match self {
            Self::Sigungu => 5,
            Self::LegalDong => 8,
        }
    }
}

/// The key of the finished answer to what the regions of `level` sold for of `kind`.
#[must_use]
pub fn regions_key(kind: DealKind, level: DealRegionLevel) -> String {
    format!("{}-{}", kind.name(), level.name())
}

impl ZoneGroup {
    /// The groups in the order they are shown, which is `config/deal-zones.json`'s: the deals' files hold a group by its
    /// place here.
    pub const PLACES: [Self; 8] = [
        Self::Industrial,
        Self::PlannedManagement,
        Self::OtherManagement,
        Self::AgricultureForestryNature,
        Self::Green,
        Self::Residential,
        Self::Commercial,
        Self::Other,
    ];

    /// The group at `place` of [`Self::PLACES`].
    #[must_use]
    pub fn at(place: usize) -> Self {
        Self::PLACES.get(place).copied().unwrap_or(Self::Other)
    }
}

/// The price over the land of those of `deals` that sold whole.
pub fn whole_price<'a>(deals: impl IntoIterator<Item = &'a SoldDeal>) -> AreaPrice {
    let whole = deals
        .into_iter()
        .filter(|deal| deal.sold == SoldPart::Whole);
    area_price(
        PriceBasis::Land,
        whole.filter_map(|deal| deal.price_10k_krw_per_m2),
    )
}

/// The price over the building of those of `deals` that sold whole.
pub fn whole_price_by_building<'a>(deals: impl IntoIterator<Item = &'a SoldDeal>) -> AreaPrice {
    let whole = deals
        .into_iter()
        .filter(|deal| deal.sold == SoldPart::Whole);
    area_price(
        PriceBasis::Building,
        whole.filter_map(|deal| deal.price_10k_krw_per_building_m2),
    )
}

/// The price of those of `deals` that sold a unit.
pub fn unit_price<'a>(deals: impl IntoIterator<Item = &'a SoldDeal>) -> AreaPrice {
    let units = deals.into_iter().filter(|deal| deal.sold == SoldPart::Unit);
    area_price(
        PriceBasis::Building,
        units.filter_map(|deal| deal.price_10k_krw_per_m2),
    )
}

/// How many `prices` there are, and their median to one decimal.
fn area_price(basis: PriceBasis, prices: impl Iterator<Item = f64>) -> AreaPrice {
    let mut prices: Vec<f64> = prices.collect();
    prices.sort_by(f64::total_cmp);
    let count = prices.len();
    let median = (count >= FEWEST_PRICED)
        .then(|| f64::midpoint(prices[(count - 1) / 2], prices[count / 2]))
        .map(|median| (median * 10.0).round() / 10.0);
    AreaPrice {
        basis,
        deal_count: counted(count),
        median_10k_krw_per_m2: median,
    }
}

/// A count as an answer tells it.
fn counted(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// The figures of `deals` by year, the oldest first.
pub fn by_year<'a>(deals: impl IntoIterator<Item = &'a SoldDeal>) -> Vec<YearDeals> {
    let mut years: BTreeMap<i32, Vec<&SoldDeal>> = BTreeMap::new();
    for deal in deals {
        years.entry(deal.day.year()).or_default().push(deal);
    }
    let figures = years.into_iter().map(|(year, deals)| YearDeals {
        year,
        deal_count: counted(deals.len()),
        whole_price: whole_price(deals.iter().copied()),
        whole_price_by_building: whole_price_by_building(deals.iter().copied()),
        unit_price: unit_price(deals.iter().copied()),
    });
    figures.collect()
}

/// The figures of those of `deals` of the three years to the day `today`, by zoning.
pub fn by_zone<'a>(deals: impl IntoIterator<Item = &'a SoldDeal>, today: NaiveDate) -> ZoneDeals {
    let from = first_day(today, ZONE_MONTHS);
    let mut zones: BTreeMap<ZoneGroup, Vec<&SoldDeal>> = BTreeMap::new();
    for deal in deals {
        if (from..=today).contains(&deal.day) {
            zones.entry(deal.zone).or_default().push(deal);
        }
    }
    let groups = zones.into_iter().map(|(zone, deals)| ZoneGroupDeals {
        zone,
        deal_count: counted(deals.len()),
        whole_price: whole_price(deals.iter().copied()),
        unit_price: unit_price(deals.iter().copied()),
    });
    ZoneDeals {
        from: from.to_string(),
        to: today.to_string(),
        groups: groups.collect(),
    }
}

/// The first day of the `months` that end with the day `last`.
#[must_use]
pub fn first_day(last: NaiveDate, months: Months) -> NaiveDate {
    let before = last.checked_sub_months(months);
    let first = before.and_then(|before| before.checked_add_days(Days::new(1)));
    first.unwrap_or(NaiveDate::MIN)
}
