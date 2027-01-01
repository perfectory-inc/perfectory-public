//! What a published listing is found by and shown with beside its own fields: its point, its address, the complex around
//! it and what the public documents say of its land and of the building it offers.
//!
//! The land is the parcels the listing names and, when it names a building, every parcel that building stands on, as the
//! data API gathers them (`GET /v1/places/{place_id}/building-sites`). Each parcel's values are its served documents'.
//! They are read when the listing is written, and of a published one again once every door answers from another edition
//! of the parcels, and once a day. A value one parcel does not tell is left out, never guessed from the others; a document
//! that did not answer, or was of another edition than the rest, leaves the listing's values as they were, to be read
//! again. So does a parcel the registry names no land of today for: what was known of the land stays, and the listing is
//! found at the parcel standing on its spot now (`now_at`), at its own place still when none does.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, LazyLock},
    time::Duration,
};

use anyhow::Context as _;
use foundation_shared_kernel::ids::PlaceId;
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use tokio::time::Instant;
use utoipa::ToSchema;
use uuid::Uuid;

use super::{Edition, Place, Places, ON_READ};
use crate::{
    fields::{lines, Fields},
    AppState,
};

/// The parcels read at once.
const AT_ONCE: usize = 4;
/// The parcels left out read at once, while one who opens the listing waits.
const LEFT_OUT_AT_ONCE: usize = 16;
/// The most listings one round reads: about what a minute reads, so all that are out follow a new edition together.
const MOST_A_ROUND: i64 = 1000;
/// How long a listing a server took to read is left to it: longer than a reading takes. One that failed is read after it.
const TAKEN: &str = "interval '2 minutes'";
/// Which reading of the documents this is. One that tells more has a higher number, and what was read before it is read again.
const READING: i32 = 6;
/// A listing that is not over: out, or being made or changed.
const NOT_OVER: &str = "NOT (publication = 'closed' AND revision = 'none')";
/// The one table of 지목: a category's legal name and its code.
const LAND_CATEGORIES: &str = include_str!("../../../../config/land-categories.contract.json");
/// The grades of a deal of a masked lot, which counts only when it has one parcel (`place_tier`).
const INFERRED: &str = "inferred_";
const ONE_PARCEL: [&str; 2] = ["linked", "sole"];

/// The code of each 지목 by its legal name.
static CATEGORY: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct Table {
        categories: Vec<Category>,
    }
    #[derive(Deserialize)]
    struct Category {
        code: String,
        name: String,
    }
    serde_json::from_str::<Table>(LAND_CATEGORIES)
        .map(|table| {
            let named = table.categories.into_iter();
            named.map(|one| (one.name, one.code)).collect()
        })
        .unwrap_or_default()
});

#[derive(Deserialize)]
struct BuildingSites {
    sites: Vec<Site>,
}

#[derive(Deserialize)]
struct Site {
    lots: Vec<Lot>,
    land_area_unknown_reason: Option<String>,
}

#[derive(Deserialize)]
struct Lot {
    pnu: String,
    place_id: Option<String>,
    state: String,
}

#[derive(Default, Deserialize)]
struct ParcelDocument {
    characteristics: Option<Ledger>,
    forest_ledger: Option<Ledger>,
    #[serde(default)]
    zonings: Option<Vec<Zoning>>,
    price: Option<Price>,
}

impl ParcelDocument {
    /// The parcel's area by the land ledger, or the forest ledger where there is none.
    fn area_m2(&self) -> Option<f64> {
        [&self.characteristics, &self.forest_ledger]
            .into_iter()
            .flatten()
            .find_map(|ledger| ledger.area_m2.filter(|area| *area > 0.0))
    }
}

#[derive(Deserialize)]
struct Ledger {
    land_category: Option<String>,
    area_m2: Option<f64>,
}

#[derive(Deserialize)]
struct Zoning {
    zone_code: Option<String>,
    zone_name: Option<String>,
    inclusion_code: Option<String>,
}

#[derive(Deserialize)]
struct Price {
    price_per_m2: Option<f64>,
}

#[derive(Deserialize)]
struct Regions {
    found: Vec<FoundRegion>,
}

#[derive(Deserialize)]
struct FoundRegion {
    region: Option<Region>,
}

#[derive(Deserialize)]
struct Region {
    full_name: String,
}

/// A parcel's buildings, or the first page of one too large for one answer; page `n` is at `<pnu>/<n>`.
#[derive(Deserialize)]
struct BuildingDocument {
    site: Option<SiteTotals>,
    #[serde(default)]
    buildings: Vec<Building>,
    #[serde(default)]
    unlinked_units: Vec<Unit>,
    /// Too many buildings to serve: there are some.
    withheld: Option<String>,
    page: Option<Page>,
    source: Option<Source>,
}

#[derive(Deserialize)]
struct Page {
    count: u32,
}

#[derive(Clone, Deserialize, Eq, PartialEq)]
struct Source {
    iceberg_snapshot_id: String,
}

/// What the register says of all that stands on the parcel together.
#[derive(Deserialize)]
struct SiteTotals {
    floor_area_m2: Option<f64>,
}

#[derive(Deserialize)]
struct Building {
    register_pk: String,
    #[serde(default)]
    is_annex: bool,
    floor_area_m2: Option<f64>,
    built_year: Option<i32>,
    #[serde(default)]
    units: Vec<Unit>,
}

#[derive(Deserialize)]
struct Unit {
    id: String,
    exclusive_area_m2: Option<f64>,
    building_name: Option<String>,
    floor_label: Option<String>,
    dong_name: Option<String>,
    ho_name: Option<String>,
}

#[derive(Deserialize)]
struct TradesDocument {
    real_transaction: Option<Trades>,
}

#[derive(Deserialize)]
struct Trades {
    #[serde(default)]
    transactions: Vec<Deal>,
}

#[derive(Deserialize)]
struct Deal {
    #[serde(rename = "deal_date")]
    date: Option<String>,
    #[serde(default)]
    cancelled: Option<bool>,
    place_identity_grade: Option<String>,
    place_tier: Option<String>,
}

/// What one parcel's documents say.
#[derive(Clone, Debug, Default, PartialEq)]
struct Parcel {
    land_category_code: Option<String>,
    area_m2: Option<f64>,
    zone_codes: Vec<String>,
    /// The name of its main one.
    zone_name: Option<String>,
    price_per_m2: Option<f64>,
    last_trade_month: Option<i32>,
    has_building: bool,
    /// The floor area of all that stands on it.
    site_floor_area_m2: Option<f64>,
    /// What is told of each building by its register number, and of each unit by its id; read of a listing that names one.
    told: BTreeMap<String, Told>,
}

/// What the register says of one building or one unit of it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Told {
    area_m2: Option<f64>,
    /// The two of a building's alone: its year, and whether it is an annex.
    built_year: Option<i32>,
    is_annex: Option<bool>,
    /// The three of a unit's alone; its name is its number after its building's: `가동 701`.
    building_name: Option<String>,
    floor_label: Option<String>,
    unit_name: Option<String>,
}

/// One thing a listing offers of a building.
#[derive(Clone, Copy)]
enum Offered<'a> {
    /// A part no register tells, of the area the lister wrote.
    Written(Option<f64>),
    Unit(&'a Told),
    /// A whole one, and the parcel it stands on.
    Building(&'a Parcel, &'a Told),
    Unknown,
}

/// What the register says of the buildings or of the units a listing offers.
#[derive(Debug, Default, PartialEq)]
struct Offer {
    floor_area_m2: Option<f64>,
    built_year: Option<i32>,
    building_name: Option<String>,
    floor_label: Option<String>,
    unit_name: Option<String>,
}

/// What a listing is found by.
#[derive(Debug, Default, PartialEq)]
struct Values {
    land_category_codes: Option<Vec<String>>,
    area_m2: Option<f64>,
    zone_codes: Option<Vec<String>>,
    price_per_m2: Option<f64>,
    last_trade_month: Option<i32>,
    has_building: Option<bool>,
}

/// A listing's land.
#[derive(Debug, Default)]
struct Land {
    /// The numbers its places have today, which the documents are opened by.
    pnus: BTreeSet<String>,
    /// Whether these are all of it: no parcel it may have is missing.
    whole: bool,
    /// Whether the registry has land standing today for every place the listing names.
    stands: bool,
    /// Of each parcel the listing names, the place on its spot now; none of one that has no place yet.
    now_at: Vec<Option<String>>,
    /// The first parcel, while it stands.
    first: Option<Place>,
    /// While it does not, the number of the one on its spot now.
    number_there: Option<String>,
}

/// The address of the parcel `pnu` of the legal dong named `dong`: its lot number as its register writes it, a parcel of
/// the forest register's (임야대장, an 11th digit of 2) after a 산.
fn address(dong: &str, pnu: &str) -> Option<String> {
    let number = |at: std::ops::Range<usize>| pnu.get(at)?.parse::<u16>().ok();
    let (main, sub) = (number(11..15)?, number(15..19)?);
    let mountain = if pnu.as_bytes().get(10) == Some(&b'2') {
        "산 "
    } else {
        ""
    };
    let sub = if sub == 0 {
        String::new()
    } else {
        format!("-{sub}")
    };
    Some(format!("{dong} {mountain}{main}{sub}"))
}

/// What a listing that says `fields` offers, as told of its `parcels`.
fn offered<'a>(fields: &Fields, parcels: &'a [Parcel]) -> Vec<Offered<'a>> {
    let whole = fields.get("scope").is_none_or(|scope| scope != "part");
    lines(fields, "spaces")
        .map(|space| {
            let named = |name: &str| {
                let id = space.get(name)?.as_str()?;
                parcels
                    .iter()
                    .find_map(|parcel| Some((parcel, parcel.told.get(id)?)))
            };
            if space.contains_key("area_m2") {
                Offered::Written(space.get("area_m2").and_then(Value::as_f64))
            } else if space.contains_key("unit_id") {
                named("unit_id").map_or(Offered::Unknown, |(_, told)| Offered::Unit(told))
            } else if whole && !space.contains_key("name") && !space.contains_key("floors") {
                named("building_register_key").map_or(Offered::Unknown, |(parcel, told)| {
                    Offered::Building(parcel, told)
                })
            } else {
                Offered::Unknown
            }
        })
        .collect()
}

/// The register's own total of the floor on a listing's `parcels`, when every building there is `offered` and one parcel has
/// them all: a site over several is told whole at one of them, and the others' buildings would count twice.
fn whole_site(offered: &[Offered<'_>], parcels: &[Parcel]) -> Option<f64> {
    let built: Vec<&Parcel> = parcels
        .iter()
        .filter(|parcel| parcel.has_building)
        .collect();
    let [only] = built[..] else {
        return None;
    };
    let is_building = |told: &&Told| told.is_annex.is_some();
    let standing = only.told.values().filter(is_building).count();
    let is_whole = |one: &Offered<'_>| matches!(one, Offered::Building(..));
    let every = standing > 0 && standing == offered.len() && offered.iter().all(is_whole);
    only.site_floor_area_m2.filter(|_| every)
}

/// What `offered` is together. The floor area is the `site`'s when that is offered whole, else a whole building's, a unit's
/// own, and what the lister wrote of a part no register tells: none when one of them is not known. The year is the largest
/// building's of those offered whole; the building's name and the floor are the units', when every one says the same, and
/// the unit's name is the first one's.
fn offer(offered: &[Offered<'_>], site: Option<f64>) -> Offer {
    let main_offered_on = |parcel: &Parcel| {
        offered.iter().any(|one| {
            matches!(one, Offered::Building(on, told)
                if told.is_annex == Some(false) && std::ptr::eq(*on, parcel))
        })
    };
    let areas: Option<Vec<f64>> = offered
        .iter()
        // The register counts an annex in its main building's area already.
        .filter(|one| {
            !matches!(one, Offered::Building(parcel, told)
                if told.is_annex == Some(true) && main_offered_on(parcel))
        })
        .map(|one| match one {
            Offered::Written(area) => *area,
            Offered::Unit(told) | Offered::Building(_, told) => told.area_m2,
            Offered::Unknown => None,
        })
        .collect();
    let largest = offered
        .iter()
        .filter_map(|one| match one {
            Offered::Building(_, told) => Some(*told),
            _ => None,
        })
        .max_by(|a, b| a.area_m2.partial_cmp(&b.area_m2).unwrap_or(Ordering::Equal));
    let every = |of: fn(&Told) -> Option<&String>| {
        let said: Option<BTreeSet<&String>> = offered
            .iter()
            .map(|one| match one {
                Offered::Unit(told) => of(told),
                _ => None,
            })
            .collect();
        said.filter(|said| said.len() == 1)?.pop_first().cloned()
    };
    Offer {
        floor_area_m2: site.or_else(|| {
            let areas = areas.filter(|areas| !areas.is_empty())?;
            Some(areas.iter().sum())
        }),
        built_year: largest.and_then(|told| told.built_year),
        building_name: every(|told| told.building_name.as_ref()),
        floor_label: every(|told| told.floor_label.as_ref()),
        unit_name: match offered.first() {
            Some(Offered::Unit(told)) => told.unit_name.clone(),
            _ => None,
        },
    }
}

/// The newest confirmed, uncancelled deal's month, `YYYYMM`.
fn last_trade_month(deals: &[Deal]) -> Option<i32> {
    deals
        .iter()
        .filter(|deal| deal.cancelled != Some(true))
        .filter(|deal| {
            deal.place_identity_grade
                .as_deref()
                .is_some_and(|grade| !grade.starts_with(INFERRED))
                || deal
                    .place_tier
                    .as_deref()
                    .is_some_and(|tier| ONE_PARCEL.contains(&tier))
        })
        .filter_map(|deal| {
            deal.date
                .as_deref()?
                .get(..7)?
                .replace('-', "")
                .parse()
                .ok()
        })
        .max()
}

/// `parcels`' values together. `land_offered` is whether the land itself is offered: a room's listing has none.
fn together(parcels: &[Parcel], whole: bool, land_offered: bool) -> Values {
    let codes = |of: &dyn Fn(&Parcel) -> Vec<String>| {
        let codes: BTreeSet<String> = parcels.iter().flat_map(of).collect();
        (!codes.is_empty()).then(|| codes.into_iter().collect())
    };
    let areas: Option<Vec<f64>> = parcels.iter().map(|parcel| parcel.area_m2).collect();
    let area = areas
        .filter(|areas| whole && !areas.is_empty())
        .map(|areas| areas.iter().sum::<f64>());
    let price = match parcels {
        [only] if whole => only.price_per_m2,
        _ => parcels
            .iter()
            .map(|parcel| Some(parcel.price_per_m2? * parcel.area_m2?))
            .sum::<Option<f64>>()
            .zip(area)
            .map(|(worth, area)| worth / area),
    };
    Values {
        land_category_codes: codes(&|parcel| parcel.land_category_code.iter().cloned().collect()),
        area_m2: area.filter(|_| land_offered),
        zone_codes: codes(&|parcel| parcel.zone_codes.clone()),
        price_per_m2: price,
        last_trade_month: parcels
            .iter()
            .filter_map(|parcel| parcel.last_trade_month)
            .max(),
        has_building: (!parcels.is_empty())
            .then(|| parcels.iter().any(|parcel| parcel.has_building)),
    }
}

/// The places of the parcels under its buildings that the listing of `fields` leaves out. They are a member's own words,
/// and each becomes a part of the registry's address: a text that is no place's id leaves nothing out.
fn excluded(fields: &Fields) -> impl Iterator<Item = &str> {
    let places = fields.get("excluded_place_ids").and_then(Value::as_array);
    let ids = places.into_iter().flatten().filter_map(Value::as_str);
    ids.filter(|id| PlaceId::parse(id).is_some())
}

/// 건물이 함께 서 있는데 내놓지 않는 필지 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct LeftOut {
    /// 그 필지의 장소.
    pub place_id: String,
    /// 지금의 필지 번호. 지금 없는 필지이거나 제때 읽지 못했으면 null.
    #[schema(required = true)]
    pub pnu: Option<String>,
    /// 대장의 면적 (㎡). 모르면 null.
    #[schema(required = true)]
    pub area_m2: Option<f64>,
}

/// The parcels the listing of `fields` leaves out, as they are today; one not told within [`ON_READ`] has no number.
pub async fn left_out(places: Option<&Places>, fields: &Fields) -> Vec<LeftOut> {
    let ids: Vec<String> = excluded(fields).map(str::to_owned).collect();
    let (by, edition) = (Instant::now() + ON_READ, &Edition::new());
    let told = |place_id: String| async move {
        let asked = async {
            match places {
                Some(places) => places.numbered(&place_id, edition).await,
                None => Ok(None),
            }
        };
        let found = match tokio::time::timeout_at(by, asked).await {
            Ok(Ok(found)) => found,
            Ok(Err(error)) => {
                tracing::info!(
                    error = format!("{error:#}"),
                    "a parcel left out was not read"
                );
                None
            }
            Err(_) => None,
        };
        let (pnu, area_m2) = found.map_or((None, None), |(pnu, area)| (Some(pnu), area));
        LeftOut {
            place_id,
            pnu,
            area_m2,
        }
    };
    stream::iter(ids)
        .map(told)
        .buffered(LEFT_OUT_AT_ONCE)
        .collect()
        .await
}

impl Places {
    /// The number the parcel at `place_id` has today, with its area; none when no parcel stands there.
    async fn numbered(
        &self,
        place_id: &str,
        edition: &Edition,
    ) -> anyhow::Result<Option<(String, Option<f64>)>> {
        let place = self.today(place_id, edition).await?;
        let Some(pnu) = place.as_ref().and_then(Place::number) else {
            return Ok(None);
        };
        let url = format!("{}{pnu}", self.parcels);
        let document = self
            .read::<ParcelDocument>(self.documents.get(url), edition)
            .await?;
        Ok(Some((
            pnu,
            document.and_then(|document| document.area_m2()),
        )))
    }

    /// The land of a listing that says `fields`.
    async fn land(&self, fields: &Fields, edition: &Edition) -> anyhow::Result<Land> {
        let mut land = Land {
            whole: true,
            stands: true,
            ..Land::default()
        };
        let text =
            |line: &Fields, name: &str| line.get(name).and_then(Value::as_str).map(str::to_owned);
        let builds = lines(fields, "spaces").next().is_some();
        let mut left_out = BTreeSet::new();
        for id in excluded(fields).filter(|_| builds) {
            let place = self.today(id, edition).await?;
            left_out.insert(place.map_or_else(|| id.to_owned(), |place| place.id));
        }
        for (at, parcel) in lines(fields, "parcels").enumerate() {
            let Some(place_id) = text(parcel, "place_id") else {
                land.whole = false;
                land.now_at.push(None);
                continue;
            };
            let place = self.today(&place_id, edition).await?;
            let place_id = place.as_ref().map_or(place_id, |place| place.id.clone());
            let there = place.as_ref().and_then(|place| place.now_at.clone());
            land.now_at
                .push(Some(there.clone().unwrap_or_else(|| place_id.clone())));
            let Some(pnu) = place.as_ref().and_then(Place::number) else {
                land.whole = false;
                land.stands = false;
                if let Some(there) = there.filter(|_| at == 0) {
                    let there = self.today(&there, edition).await?;
                    land.number_there = there.and_then(|place| place.number());
                }
                continue;
            };
            land.pnus.insert(pnu);
            if at == 0 {
                land.first = place;
            }
            if !builds {
                continue;
            }
            let url = format!("{}/v1/places/{place_id}/building-sites", self.data_api);
            let Some(sites) = self
                .read::<BuildingSites>(self.registry.get(url), edition)
                .await?
            else {
                land.whole = false;
                continue;
            };
            for site in sites.sites {
                // One without an area is told by its own document; the other reasons hide a parcel.
                land.whole &= site
                    .land_area_unknown_reason
                    .is_none_or(|reason| reason == "lot_without_area");
                for lot in site.lots {
                    let stays_out = lot
                        .place_id
                        .as_deref()
                        .is_some_and(|place| left_out.contains(place));
                    if lot.state == "live" && !stays_out {
                        land.pnus.insert(lot.pnu);
                    }
                }
            }
        }
        Ok(land)
    }

    /// What the register names at the parcel `pnu`: its buildings by their numbers, and their units by their ids.
    ///
    /// # Errors
    /// The parcel's building document did not answer, or was published between two of its pages.
    pub async fn named(&self, pnu: &str) -> anyhow::Result<BTreeSet<String>> {
        let (url, edition) = (format!("{}{pnu}", self.buildings), Edition::new());
        let Some(first) = self
            .read::<BuildingDocument>(self.documents.get(&url), &edition)
            .await?
        else {
            return Ok(BTreeSet::new());
        };
        Ok(self
            .told(&url, first, &edition)
            .await?
            .into_keys()
            .collect())
    }

    /// What `first`, the building document at `url`, tells of each building and unit with its other pages.
    async fn told(
        &self,
        url: &str,
        first: BuildingDocument,
        edition: &Edition,
    ) -> anyhow::Result<BTreeMap<String, Told>> {
        fn add(page: BuildingDocument, told: &mut BTreeMap<String, Told>) {
            let known = |area: Option<f64>| area.filter(|area| *area > 0.0);
            let said = |text: Option<String>| text.filter(|text| !text.trim().is_empty());
            let mut units = page.unlinked_units;
            for building in page.buildings {
                units.extend(building.units);
                let of = Told {
                    area_m2: known(building.floor_area_m2),
                    built_year: building.built_year,
                    is_annex: Some(building.is_annex),
                    ..Told::default()
                };
                told.insert(building.register_pk, of);
            }
            told.extend(units.into_iter().map(|unit| {
                let dong = said(unit.dong_name);
                let of = Told {
                    area_m2: known(unit.exclusive_area_m2),
                    building_name: said(unit.building_name),
                    floor_label: said(unit.floor_label),
                    unit_name: said(unit.ho_name)
                        .map(|ho| dong.map_or_else(|| ho.clone(), |dong| format!("{dong} {ho}"))),
                    ..Told::default()
                };
                (unit.id, of)
            }));
        }
        let mut told = BTreeMap::new();
        let source = first.source.clone();
        let pages = first.page.as_ref().map_or(1, |page| page.count);
        add(first, &mut told);
        for at in 2..=pages {
            let page = self
                .read::<BuildingDocument>(self.documents.get(format!("{url}/{at}")), edition)
                .await?;
            let page = page
                .filter(|page| page.source == source)
                .context("a building document was published between two of its pages")?;
            add(page, &mut told);
        }
        Ok(told)
    }

    /// The address of the parcel `pnu`, its legal dong named by the data API as the place is: a parcel's document is of the
    /// numbers it was baked by, and there is none yet under a number that changed since.
    async fn address(&self, pnu: &str, edition: &Edition) -> anyhow::Result<Option<String>> {
        let Some(dong) = pnu.get(..10) else {
            return Ok(None);
        };
        let url = format!("{}/v1/regions:lookup?codes={dong}", self.data_api);
        let named = self
            .read::<Regions>(self.registry.get(url), edition)
            .await?;
        Ok(named
            .and_then(|named| named.found.into_iter().next()?.region)
            .and_then(|region| address(&region.full_name, pnu)))
    }

    /// What the documents of the parcel `pnu` say, and what of its buildings and units when the listing `builds`.
    async fn parcel(&self, pnu: &str, builds: bool, edition: &Edition) -> anyhow::Result<Parcel> {
        let trades = self
            .parcels
            .replace("/by-pnu/", "/real-transaction/by-pnu/");
        let [document, buildings, trades] =
            [&self.parcels, &self.buildings, &trades].map(|under| format!("{under}{pnu}"));
        let (document, building, trades) = tokio::try_join!(
            self.read::<ParcelDocument>(self.documents.get(document), edition),
            self.read::<BuildingDocument>(self.documents.get(&buildings), edition),
            self.read::<TradesDocument>(self.documents.get(trades), edition),
        )?;
        let has_building = building
            .as_ref()
            .is_some_and(|document| !document.buildings.is_empty() || document.withheld.is_some());
        let site_floor_area_m2 = building
            .as_ref()
            .and_then(|document| document.site.as_ref()?.floor_area_m2);
        let told = match building {
            Some(first) if builds => self.told(&buildings, first, edition).await?,
            _ => BTreeMap::new(),
        };
        let document = document.unwrap_or_default();
        let area_m2 = document.area_m2();
        let zones: BTreeMap<String, Option<String>> = document
            .zonings
            .unwrap_or_default()
            .into_iter()
            .filter(|zoning| zoning.inclusion_code.as_deref() == Some("1"))
            .filter_map(|zoning| Some((zoning.zone_code?, zoning.zone_name)))
            .collect();
        Ok(Parcel {
            land_category_code: document
                .characteristics
                .as_ref()
                .and_then(|land| CATEGORY.get(land.land_category.as_deref()?.trim()).cloned()),
            area_m2,
            // 일반공업지역 before the 도시지역 it is a part of: a code that ends in 001 is a whole one.
            zone_name: zones
                .iter()
                .min_by_key(|(code, _)| code.ends_with("001"))
                .and_then(|(_, name)| name.clone()),
            zone_codes: zones.into_keys().collect(),
            price_per_m2: document.price.and_then(|price| price.price_per_m2),
            last_trade_month: trades
                .and_then(|trades| trades.real_transaction)
                .and_then(|trades| last_trade_month(&trades.transactions)),
            has_building,
            site_floor_area_m2,
            told,
        })
    }
}

/// Reads the values of the listing `listing_id` and writes them on its row, unless it changed meanwhile or is over.
///
/// # Errors
/// The data API or a document did not answer, or not all of one edition, or the store refuses the read or the write.
pub async fn read(places: &Places, pool: &PgPool, listing_id: Uuid) -> anyhow::Result<()> {
    let row: Option<(i32, sqlx::types::Json<Fields>)> = sqlx::query_as(&format!(
        "SELECT version, body FROM listing.listing WHERE listing_id = $1 AND {NOT_OVER}"
    ))
    .bind(listing_id)
    .fetch_optional(pool)
    .await?;
    let Some((version, sqlx::types::Json(fields))) = row else {
        return Ok(());
    };
    let edition = &Edition::new();
    let land = places.land(&fields, edition).await?;
    let builds = lines(&fields, "spaces").next().is_some();
    let mut read: BTreeMap<String, Parcel> = stream::iter(land.pnus)
        .map(|pnu| async move {
            let parcel = places.parcel(&pnu, builds, edition).await?;
            anyhow::Ok((pnu, parcel))
        })
        .buffer_unordered(AT_ONCE)
        .try_collect()
        .await?;
    let first = land.first.as_ref();
    let pnu = first.and_then(Place::number);
    let (address, zone_name) = match &pnu {
        Some(pnu) => (
            places.address(pnu, edition).await?,
            read.get_mut(pnu).and_then(|parcel| parcel.zone_name.take()),
        ),
        None => (None, None),
    };
    let parcels: Vec<Parcel> = read.into_values().collect();
    let offered = offered(&fields, &parcels);
    // No parcel of it is missing, nor left out by its lister.
    let whole = land.whole && !fields.contains_key("excluded_place_ids");
    let site = whole_site(&offered, &parcels).filter(|_| whole);
    let offer = offer(&offered, site);
    // One that never said is read as offering its land.
    let land_offered = fields.get("scope").is_none_or(|scope| scope == "all");
    let values = together(&parcels, land.whole, land_offered);
    // Of land that does not stand, what was known stays.
    let columns: String = [
        ("land_category_codes", 6),
        ("area_m2", 7),
        ("zone_codes", 8),
        ("price_per_m2", 9),
        ("last_trade_month", 10),
        ("has_building", 11),
        ("floor_area_m2", 13),
        ("zone_name", 15),
        ("built_year", 16),
        ("building_name", 17),
        ("floor_label", 18),
        ("unit_name", 24),
    ]
    .map(|(column, at)| {
        format!("{column} = CASE WHEN $20 THEN ${at} ELSE coalesce({column}, ${at}) END, ")
    })
    .concat();
    sqlx::query(&format!(
        "UPDATE listing.listing SET {columns} now_at = $21, pnu = coalesce($3, $22, pnu), \
             point = coalesce(public.ST_SetSRID(public.ST_MakePoint($4, $5), 4326), point), \
             address = coalesce($12, address), \
             enclosing_complex_id = CASE WHEN $3 IS NULL THEN enclosing_complex_id ELSE $14 END, \
             place_reading = $19, place_edition = $23, place_read_at = now(), place_taken_at = NULL \
         WHERE listing_id = $1 AND version = $2"
    ))
    .bind(listing_id)
    .bind(version)
    .bind(pnu)
    .bind(first.and_then(|place| place.lon))
    .bind(first.and_then(|place| place.lat))
    .bind(values.land_category_codes)
    .bind(values.area_m2)
    .bind(values.zone_codes)
    .bind(values.price_per_m2)
    .bind(values.last_trade_month)
    .bind(values.has_building)
    .bind(address)
    .bind(offer.floor_area_m2)
    .bind(first.and_then(|place| place.enclosing_complex_id.as_deref()))
    .bind(zone_name)
    .bind(offer.built_year)
    .bind(offer.building_name)
    .bind(offer.floor_label)
    .bind(READING)
    .bind(land.stands)
    .bind(&land.now_at)
    .bind(&land.number_there)
    .bind(edition.get())
    .bind(offer.unit_name)
    .execute(pool)
    .await?;
    Ok(())
}

/// [`read`] in the background, right after a write of `listing_id`, when its land's values are not there.
pub(crate) fn read_soon(state: &AppState, listing_id: Uuid) {
    let (Some(places), pool) = (state.places.clone(), state.pool.clone()) else {
        return;
    };
    tokio::spawn(async move {
        let missing: sqlx::Result<bool> = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM listing.listing WHERE listing_id = $1 AND place_read_at IS NULL)",
        )
        .bind(listing_id)
        .fetch_one(&pool)
        .await;
        if missing.unwrap_or(false) {
            read_or_say(&places, &pool, listing_id).await;
        }
    });
}

async fn read_or_say(places: &Places, pool: &PgPool, listing_id: Uuid) {
    if let Err(error) = read(places, pool, listing_id).await {
        tracing::warn!(%listing_id, error = format!("{error:#}"), "a listing's land was not read");
    }
}

/// Takes the listing `listing_id` to read, when it is `due` still and no server has it.
async fn take(
    pool: &PgPool,
    due: &str,
    edition: Option<&str>,
    listing_id: Uuid,
) -> sqlx::Result<bool> {
    let taken = sqlx::query(&format!(
        "UPDATE listing.listing SET place_taken_at = now() WHERE listing_id = $1 AND {due} \
           AND (place_taken_at IS NULL OR place_taken_at < now() - {TAKEN})"
    ))
    .bind(listing_id)
    .bind(edition)
    .execute(pool)
    .await?;
    Ok(taken.rows_affected() == 1)
}

/// [`read`]s the listings `which` names and, when the doors answer from an `edition`, the published ones read in another:
/// the published first, and the longest unread first of them. Each is read by one of the servers that do this at once.
async fn round(
    places: &Places,
    pool: &PgPool,
    which: &str,
    edition: Option<String>,
    most: Option<i64>,
) {
    let due = format!(
        "(({which}) OR (publication = 'published' AND place_edition IS DISTINCT FROM coalesce($2, place_edition)))"
    );
    let edition = edition.as_deref();
    let ids: sqlx::Result<Vec<Uuid>> = sqlx::query_scalar(&format!(
        "SELECT listing_id FROM listing.listing WHERE body->'parcels' @? '$[*] ? (exists(@.place_id))' AND {due} \
         ORDER BY publication <> 'published', place_read_at NULLS FIRST, listing_id LIMIT $1"
    ))
    .bind(most)
    .bind(edition)
    .fetch_all(pool)
    .await;
    match ids {
        Ok(ids) => {
            let due = due.as_str();
            stream::iter(ids)
                .for_each_concurrent(AT_ONCE, |listing_id| async move {
                    match take(pool, due, edition, listing_id).await {
                        Ok(true) => read_or_say(places, pool, listing_id).await,
                        Ok(false) => {}
                        Err(error) => {
                            tracing::error!(%listing_id, %error, "a listing was not taken to read its land");
                        }
                    }
                })
                .await;
        }
        Err(error) => tracing::error!(%error, "the listings to place were not read"),
    }
}

/// Reads the published listings never read, or not by this [`READING`], so that the map and the box find them from the first answer: before the
/// service opens, and no longer than `within`. What is left is [`keep`]'s.
pub(crate) async fn first_round(places: &Places, pool: &PgPool, within: Duration) {
    let which = format!(
        "publication = 'published' AND (place_read_at IS NULL OR place_reading < {READING})"
    );
    if tokio::time::timeout(within, round(places, pool, &which, None, None))
        .await
        .is_err()
    {
        tracing::warn!("opened before every published listing's land was read");
    }
}

/// [`read`]s the listings whose land is due.
///
/// They are those never read, or not by this [`READING`], and the published ones read in another edition of the parcels
/// than the doors answer from now, or a day ago; one whose place has no point yet, an hour ago.
pub async fn read_again(places: &Places, pool: &PgPool) {
    // Once a day too: trades, prices, buildings and complexes change within an edition.
    let which = format!(
        "((place_read_at IS NULL OR place_reading < {READING}) AND {NOT_OVER}) OR (publication = 'published' \
             AND place_read_at < now() - CASE WHEN point IS NULL THEN interval '1 hour' ELSE interval '1 day' END)"
    );
    let edition = places.served().await;
    round(places, pool, &which, edition, Some(MOST_A_ROUND)).await;
}

/// [`read_again`] every minute.
pub(crate) async fn keep(places: Arc<Places>, pool: PgPool) {
    let mut every = tokio::time::interval(Duration::from_secs(60));
    loop {
        every.tick().await;
        read_again(&places, &pool).await;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::{
        address, last_trade_month, offer, offered, together, whole_site, Deal, Fields, Offer,
        Parcel, Told, Values, CATEGORY,
    };

    fn parcel(area_m2: Option<f64>, price_per_m2: Option<f64>) -> Parcel {
        Parcel {
            land_category_code: Some("08".to_owned()),
            area_m2,
            zone_codes: vec!["UQA430".to_owned()],
            price_per_m2,
            last_trade_month: Some(202_601),
            has_building: false,
            ..Parcel::default()
        }
    }

    #[test]
    fn an_address_is_the_dong_and_the_lot_as_its_register_writes_it() {
        for (pnu, said) in [
            ("9999910100100010000", "가동 1"),
            ("9999910100101230045", "가동 123-45"),
            ("9999910100200010002", "가동 산 1-2"),
        ] {
            assert_eq!(address("가동", pnu).as_deref(), Some(said));
        }
        assert_eq!(address("가동", "99999"), None);
    }

    #[test]
    fn the_floor_offered_is_summed_and_one_not_known_leaves_it_out() {
        let of = |area_m2| Told {
            area_m2: Some(area_m2),
            ..Told::default()
        };
        let told = BTreeMap::from([("b".to_owned(), of(900.0)), ("u".to_owned(), of(84.5))]);
        let parcels = [Parcel {
            told,
            ..parcel(None, None)
        }];
        let building = json!({ "building_register_key": "b" });
        let unit = json!({ "unit_id": "u", "building_register_key": "b" });
        for (scope, spaces, area) in [
            (json!("all"), json!([building]), Some(900.0)),
            (serde_json::Value::Null, json!([building]), Some(900.0)),
            (json!("part"), json!([building]), None),
            (json!("part"), json!([unit]), Some(84.5)),
            (
                json!("part"),
                json!([unit, { "name": "2", "area_m2": 15.5 }]),
                Some(100.0),
            ),
            (json!("part"), json!([unit, { "name": "2" }]), None),
            (
                json!("all"),
                json!([{ "building_register_key": "c" }]),
                None,
            ),
            (json!("all"), json!([]), None),
        ] {
            let fields = Fields::from_iter([
                ("scope".to_owned(), scope.clone()),
                ("spaces".to_owned(), spaces.clone()),
            ]);
            let said = offer(&offered(&fields, &parcels), None);
            assert_eq!(said.floor_area_m2, area, "{scope} {spaces}");
        }
    }

    #[test]
    fn an_annex_is_counted_once_and_a_sites_total_is_of_all_that_stands_there_alone() {
        let built = |site, buildings: &[(&str, bool, Option<f64>)]| Parcel {
            has_building: true,
            site_floor_area_m2: Some(site),
            told: buildings
                .iter()
                .map(|&(key, is_annex, area_m2)| {
                    let told = Told {
                        area_m2,
                        is_annex: Some(is_annex),
                        ..Told::default()
                    };
                    (key.to_owned(), told)
                })
                .collect(),
            ..parcel(None, None)
        };
        let here = built(
            1250.0,
            &[
                ("main", false, Some(1000.0)),
                ("second", false, Some(200.0)),
                ("annex", true, Some(150.0)),
                ("shed", true, None),
            ],
        );
        let there = built(
            80.0,
            &[("far", false, Some(70.0)), ("hut", true, Some(10.0))],
        );
        let alone = [here.clone(), parcel(None, None)];
        let both = [here, there];
        for (parcels, keys, area) in [
            (&alone, "main second annex shed", Some(1250.0)),
            (&alone, "main second", Some(1200.0)),
            (&alone, "main annex shed", Some(1000.0)),
            (&alone, "annex", Some(150.0)),
            (&alone, "annex shed", None),
            (&both, "main second annex shed", Some(1200.0)),
            (&both, "main second annex shed far hut", Some(1270.0)),
            (&both, "annex far hut", Some(220.0)),
        ] {
            let spaces: Vec<_> = keys
                .split(' ')
                .map(|key| json!({ "building_register_key": key }))
                .collect();
            let fields = Fields::from_iter([("spaces".to_owned(), json!(spaces))]);
            let offered = offered(&fields, parcels);
            let said = offer(&offered, whole_site(&offered, parcels));
            assert_eq!(said.floor_area_m2, area, "{keys}");
        }
        assert_eq!(whole_site(&[], &alone), None);
    }

    #[test]
    fn a_listings_building_is_told_by_its_largest_and_by_what_its_units_say() {
        let building = |area_m2, built_year| Told {
            area_m2,
            built_year,
            ..Told::default()
        };
        let unit = |name: &str, floor: &str, called: &str| Told {
            building_name: Some(name.to_owned()),
            floor_label: Some(floor.to_owned()),
            unit_name: Some(called.to_owned()),
            ..Told::default()
        };
        let told: BTreeMap<String, Told> = [
            ("small", building(Some(100.0), Some(2020))),
            ("large", building(Some(900.0), Some(1998))),
            ("unmeasured", building(None, Some(1970))),
            ("701", unit("가 테크타워", "7층", "가동 701")),
            ("702", unit("가 테크타워", "7층", "가동 702")),
            ("801", unit("가 테크타워", "8층", "가동 801")),
        ]
        .map(|(id, told)| (id.to_owned(), told))
        .into();
        let parcels = [Parcel {
            told,
            ..parcel(None, None)
        }];
        let offers = |name: &str, ids: &[&str]| {
            let spaces: Vec<_> = ids.iter().map(|id| json!({ name: id })).collect();
            let fields = Fields::from_iter([("spaces".to_owned(), json!(spaces))]);
            let Offer {
                built_year,
                building_name,
                floor_label,
                unit_name,
                ..
            } = offer(&offered(&fields, &parcels), None);
            (built_year, building_name, floor_label, unit_name)
        };
        let whole = |ids: &[&str]| offers("building_register_key", ids);
        assert_eq!(
            whole(&["small", "large", "unmeasured"]),
            (Some(1998), None, None, None)
        );
        assert_eq!(whole(&["nowhere"]), (None, None, None, None));
        let rooms = |ids: &[&str]| offers("unit_id", ids);
        let (name, floor) = (Some("가 테크타워".to_owned()), Some("7층".to_owned()));
        // The first one's alone: the rest are told by how many they are.
        let called = Some("가동 701".to_owned());
        assert_eq!(
            rooms(&["701", "702"]),
            (None, name.clone(), floor, called.clone())
        );
        assert_eq!(rooms(&["701", "801"]), (None, name, None, called.clone()));
        assert_eq!(rooms(&["701", "nowhere"]), (None, None, None, called));
    }

    #[test]
    fn parcels_are_summed_and_a_value_one_does_not_tell_is_left_out() {
        let built = Parcel {
            land_category_code: Some("09".to_owned()),
            last_trade_month: Some(202_605),
            has_building: true,
            ..parcel(Some(300.0), Some(200.0))
        };
        let plain = parcel(Some(100.0), Some(1000.0));
        assert_eq!(
            together(&[plain.clone(), built], true, true),
            Values {
                land_category_codes: Some(vec!["08".to_owned(), "09".to_owned()]),
                area_m2: Some(400.0),
                zone_codes: Some(vec!["UQA430".to_owned()]),
                price_per_m2: Some(400.0),
                last_trade_month: Some(202_605),
                has_building: Some(true),
            }
        );
        let unsaid = together(&[plain.clone(), parcel(None, Some(1.0))], true, true);
        assert_eq!((unsaid.area_m2, unsaid.price_per_m2), (None, None));
        let missing = together(std::slice::from_ref(&plain), false, true);
        assert_eq!((missing.area_m2, missing.price_per_m2), (None, None));
        let room = together(&[plain], true, false);
        assert_eq!((room.area_m2, room.price_per_m2), (None, Some(1000.0)));
        assert_eq!(together(&[], false, true), Values::default());
    }

    #[test]
    fn a_trade_counts_when_it_stands_and_is_known_to_be_the_parcels() {
        let deal = |date: &str, cancelled, grade: &str, tier: Option<&str>| Deal {
            date: Some(date.to_owned()),
            cancelled: Some(cancelled),
            place_identity_grade: Some(grade.to_owned()),
            place_tier: tier.map(str::to_owned),
        };
        let deals = [
            deal("2026-09-01", true, "exact", None),
            deal("2026-08-01", false, "inferred_score", Some("candidate")),
            deal("2026-08-01", false, "inferred_same_main_lot_group", None),
            deal("2026-07-01", false, "inferred_score", Some("sole")),
            deal("2026-06-01", false, "inferred_score", Some("linked")),
            deal("2025-01-01", false, "exact", None),
        ];
        assert_eq!(last_trade_month(&deals), Some(202_607));
        assert_eq!(last_trade_month(&deals[4..]), Some(202_606));
        assert_eq!(last_trade_month(&[]), None);
    }

    #[test]
    fn a_land_category_has_its_code() {
        assert_eq!(CATEGORY.get("전").map(String::as_str), Some("01"));
        assert_eq!(CATEGORY.len(), 28);
    }
}
