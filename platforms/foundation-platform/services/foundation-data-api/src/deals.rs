//! `GET /v1/deals?kind=` with `complex_ids=` or `legal_dong_code=`: what land, shops and offices, or factories sold for
//! in one 법정동 or in the 법정동 industrial complexes stand in: by year, by zoning, and deal by deal. Worked out when
//! asked, of the deals of those 법정동 alone.
//!
//! Every standing deal of the 법정동 counts once, whether or not its parcel is known: the source masks most lot numbers,
//! and a screen of the parcels' own deals leaves those out. What was sold inside the complexes themselves is told beside
//! it (`complex_deals`).

use std::sync::Arc;

use anyhow::Context as _;
use axum::{
    extract::{rejection::QueryRejection, Query, State},
    http::StatusCode,
    response::Response,
};
use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use foundation_contracts::deals::{
    by_year, by_zone, DealKind, PriceBasis, SoldPart, YearDeals, ZoneDeals, ZoneGroup,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{
    complex_deals::{inside, InsideDeals},
    deal_regions::{asked_for, with_dongs, Asked, DealRegion},
    deal_rows::{listed, shown, Row, FIGURES},
    refusal::Refusal,
    routes::told,
    serving::{Reading, DEAL},
};

/// How many days old the newest contract may be for the figures to say how far they go.
const A_YEAR: i64 = 365;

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

/// The words that put a zoning in a group, by which the deals' lane writes each deal's.
#[derive(Debug, Deserialize)]
pub struct DealZones {
    zones: Vec<DealZone>,
}

#[derive(Debug, Deserialize)]
struct DealZone {
    zone: ZoneGroup,
    words: Vec<String>,
}

impl DealZones {
    /// Those of `config/deal-zones.json`.
    ///
    /// # Errors
    /// The file is not of that shape.
    pub fn open() -> anyhow::Result<Self> {
        serde_json::from_str(include_str!("../../../config/deal-zones.json"))
            .context("config/deal-zones.json is not the zonings' shape")
    }

    /// The group of a zoning worded `land_use`: the first it has a word of.
    fn of(&self, land_use: &str) -> ZoneGroup {
        let mut zones = self.zones.iter();
        zones
            .find(|zone| zone.words.iter().any(|word| land_use.contains(word)))
            .map_or(ZoneGroup::Other, |zone| zone.zone)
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
        (status = 503, description = "The files are missing or did not answer")
    )
)]
pub async fn deals(
    State(zones): State<Arc<DealZones>>,
    reading: Reading,
    params: Result<Query<DealsParams>, QueryRejection>,
) -> Result<Response, Refusal> {
    let Query(params) =
        params.map_err(|refused| Refusal(StatusCode::BAD_REQUEST, refused.body_text()))?;
    let zone = match (params.zone, params.land_use) {
        (Some(_), Some(_)) => {
            return Err(Refusal(
                StatusCode::BAD_REQUEST,
                "ask by zone or by land_use, not both".to_owned(),
            ))
        }
        (zone, land_use) => zone.or_else(|| land_use.as_deref().map(|words| zones.of(words))),
    };
    let asked = asked_for(params.complex_ids, params.legal_dong_code)?;
    let wanted = (params.year, zone);
    let answer = found(&reading, &asked, params.kind, wanted, day(Utc::now())).await;
    Ok(told(answer.map_err(|error| Refusal::unread(&error))?))
}

/// The day of `at` in Korea.
fn day(at: DateTime<Utc>) -> NaiveDate {
    (at + TimeDelta::hours(9)).date_naive()
}

/// The deals of `kind` of the 법정동 `asked` for, on the day `today`: those of `year` or the newest listed. With a `zone`
/// the years and the deals are of it alone.
///
/// # Errors
/// A file cannot be read: an empty answer would say no deal was reported.
async fn found(
    reading: &Reading,
    asked: &Asked,
    kind: DealKind,
    (year, zone): (Option<i32>, Option<ZoneGroup>),
    today: NaiveDate,
) -> anyhow::Result<DealsResponse> {
    let within = async {
        match asked {
            Asked::Complexes(ids) => inside(reading, ids, kind, (year, zone)).await,
            Asked::Dong(_) => Ok(None),
        }
    };
    let (within, (mut regions, regions_partial)) =
        tokio::try_join!(within, asked.regions(reading))?;
    let (inside, dongs) = within.unzip();
    with_dongs(
        &reading.open().regions,
        &mut regions,
        &dongs.unwrap_or_default(),
    );
    let mut answer = DealsResponse {
        kind,
        regions,
        regions_partial,
        zone,
        as_of: None,
        years: Vec::new(),
        zones: ZoneDeals::default(),
        deals: Vec::new(),
        inside,
    };
    if answer.regions.is_empty() {
        return Ok(answer);
    }
    let wanted = answer.regions.iter().map(|region| region.deals_of(kind));
    let read = reading.rows(DEAL, wanted.collect(), &FIGURES).await?;
    let rows = Row::all(&read)?;
    let of_zone = || {
        let rows = rows.iter();
        rows.filter(|row| zone.is_none_or(|zone| row.deal.zone == zone))
    };
    answer.as_of = as_of(reading, kind, today);
    answer.years = by_year(of_zone().map(|row| &row.deal));
    answer.zones = by_zone(rows.iter().map(|row| &row.deal), today);
    answer.deals = shown(reading, DEAL, &listed(of_zone(), year)).await?;
    Ok(answer)
}

/// The day of the newest contract of `kind` in the country; none when it is over a year before the day `today`. Not when
/// the file was written or its rows came in: both move while no newer deal is collected.
fn as_of(reading: &Reading, kind: DealKind, today: NaiveDate) -> Option<String> {
    let facts = reading.facts(&[DEAL]);
    // What is of no 시도 alone is told under `00`.
    let newest = facts.get(DEAL)?.built.get("00")?.as_of.get(kind.source())?;
    let day: NaiveDate = newest.parse().ok()?;
    ((today - day).num_days() <= A_YEAR).then(|| newest.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_begins_at_midnight_in_korea() {
        let at = |seconds| day(DateTime::UNIX_EPOCH + TimeDelta::seconds(seconds)).to_string();
        assert_eq!(at(0), "1970-01-01");
        assert_eq!(at(15 * 60 * 60 - 1), "1970-01-01");
        assert_eq!(at(15 * 60 * 60), "1970-01-02");
    }

    /// The deals' files hold a group by its place in that list.
    #[test]
    fn a_group_is_at_its_place_in_the_deals_files() -> anyhow::Result<()> {
        let zones = DealZones::open()?.zones;
        let listed: Vec<_> = zones.iter().map(|zone| zone.zone).collect();
        assert_eq!(listed, ZoneGroup::PLACES[..ZoneGroup::Other as usize]);
        Ok(())
    }

    #[test]
    fn a_zoning_is_of_the_first_group_with_a_word_of_it() -> anyhow::Result<()> {
        let words = DealZones::open()?;
        for (land_use, zone) in [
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
            ("미지정", ZoneGroup::Other),
        ] {
            assert_eq!(words.of(land_use), zone, "{land_use}");
        }
        Ok(())
    }
}
