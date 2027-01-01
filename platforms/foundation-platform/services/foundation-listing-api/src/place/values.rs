//! What a published listing is found by and shown with beside its own fields: its point, its address, the complex around
//! it and what the official sources say of its land and of the building it offers.
//!
//! The land is the parcels the listing names and, when it names a building, every parcel that building stands on. Of each
//! the data API answers all there is (`GET /v1/parcels/{place_id}`), and the units of its buildings apart (`/units`), which
//! are asked for when the listing offers one. They are read when the listing is written, and of a published one again once
//! the data API answers from another edition of the parcels, and once a day. A value one parcel does not tell is left out,
//! never guessed from the others; an answer that did not come, or was of another edition than the rest, leaves the
//! listing's values as they were, to be read again. So does a parcel that ended: what was known of the land stays, and the
//! listing is found at the parcel standing on its spot now, at its own place still when none does.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, LazyLock},
    time::Duration,
};

use foundation_shared_kernel::ids::PlaceId;
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use tokio::time::Instant;
use utoipa::ToSchema;
use uuid::Uuid;

use super::{Answer, Complex, Edition, Places, ON_READ};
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
/// Which reading of the land this is. One that tells more has a higher number, and what was read before it is read again.
const READING: i32 = 7;
/// A listing that is not over: out, or being made or changed.
const NOT_OVER: &str = "NOT (publication = 'closed' AND revision = 'none')";
/// The one table of 지목: a category's legal name and its code.
const LAND_CATEGORIES: &str = include_str!("../../../../config/land-categories.contract.json");
/// How a deal is placed when only one parcel can be its own: by the lot number its source writes, by the link of a masked
/// one confirmed, or by being the only such lot in its dong.
const ONE_PARCEL: [&str; 3] = ["exact", "linked", "sole"];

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

/// What one official source says of a parcel.
#[derive(Debug, Default, Deserialize)]
#[serde(tag = "state", content = "value", rename_all = "snake_case")]
enum Said<T> {
    Given(T),
    /// It was read, and says nothing of the parcel.
    None,
    /// It is not read yet, or not shown now.
    #[default]
    #[serde(other)]
    Untold,
}

impl<T> Said<T> {
    fn given(self) -> Option<T> {
        match self {
            Self::Given(value) => Some(value),
            Self::None | Self::Untold => None,
        }
    }
}

/// What the official sources say of a parcel, of those a listing is found by.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Sections {
    land_register: Said<LandRegister>,
    land_use_plan: Said<LandUsePlan>,
    official_price: Said<OfficialPrice>,
    deals: Said<Deals>,
    buildings: Said<Buildings>,
    building_sites: Said<Vec<Site>>,
}

#[derive(Debug, Deserialize)]
struct LandRegister {
    land_category: Option<String>,
    area_m2: Option<f64>,
}

impl LandRegister {
    /// Its area; the register writes 0 of one it does not know.
    fn area_m2(&self) -> Option<f64> {
        self.area_m2.filter(|area| *area > 0.0)
    }
}

#[derive(Debug, Deserialize)]
struct LandUsePlan {
    /// The one it is called by.
    main_zone: Option<MainZone>,
    zones: Vec<Zone>,
}

#[derive(Debug, Deserialize)]
struct MainZone {
    zone_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Zone {
    zone_code: String,
    inclusion: String,
}

#[derive(Debug, Deserialize)]
struct OfficialPrice {
    price_per_m2: f64,
}

#[derive(Debug, Deserialize)]
struct Deals {
    records: Vec<Deal>,
}

#[derive(Debug, Deserialize)]
struct Deal {
    #[serde(rename = "deal_date")]
    date: Option<String>,
    cancelled: Option<bool>,
    placed: String,
}

#[derive(Debug, Deserialize)]
struct Buildings {
    site: Option<SiteTotals>,
    buildings: Vec<Building>,
}

/// What the register says of all that stands on the parcel together.
#[derive(Debug, Deserialize)]
struct SiteTotals {
    floor_area_m2: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct Building {
    register_pk: String,
    is_annex: bool,
    floor_area_m2: Option<f64>,
    built_year: Option<i32>,
}

/// The lots a register writes one building, or all that stand together, on.
#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Site {
    register_pk: String,
    /// Not all of them when it has very many.
    lots: Vec<Lot>,
    lot_total: usize,
    /// Of every lot of it, those not among these too.
    land_area_m2: Option<f64>,
    land_area_unknown_reason: Option<String>,
}

impl Site {
    /// Whether every lot of it is among these. One without an area is told by its own answer; another reason to have no
    /// area together hides a lot.
    fn shows_all(&self) -> bool {
        let reason = self.land_area_unknown_reason.as_deref();
        self.lots.len() == self.lot_total && reason.is_none_or(|said| said == "lot_without_area")
    }

    /// Whether it has more lots than these and tells the area of them all.
    const fn is_wide(&self) -> bool {
        self.lots.len() < self.lot_total && self.land_area_m2.is_some()
    }

    /// The places of those that stand.
    fn standing(&self) -> impl Iterator<Item = &str> {
        let live = self.lots.iter().filter(|lot| lot.state == "live");
        live.filter_map(|lot| lot.place_id.as_deref())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Lot {
    place_id: Option<String>,
    state: String,
}

#[derive(Debug, Deserialize)]
struct Unit {
    id: String,
    exclusive_area_m2: Option<f64>,
    floor_label: Option<String>,
    dong_name: Option<String>,
    ho_name: Option<String>,
}

/// What is said of one parcel.
#[derive(Clone, Debug, Default, PartialEq)]
struct Parcel {
    land_category_code: Option<String>,
    area_m2: Option<f64>,
    zone_codes: Vec<String>,
    price_per_m2: Option<f64>,
    last_trade_month: Option<i32>,
    /// None while the register is not read.
    has_building: Option<bool>,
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
    /// The parcels of it that stand, by their ids.
    parcels: BTreeMap<String, Answer>,
    /// Whether a parcel it may have is missing, but for those of a site in `wide`.
    missing: bool,
    /// The sites of it with more lots than an answer names.
    wide: Vec<Site>,
    /// The parcels under its buildings that its lister leaves out, by their ids.
    left_out: BTreeMap<String, Option<Answer>>,
    /// Whether every parcel the listing names stands.
    stands: bool,
    /// Of each parcel the listing names, the place on its spot now; none of one that has no place yet.
    now_at: Vec<Option<String>>,
    /// The id of the first parcel, while it stands.
    first: Option<String>,
    /// While it does not, the number of the one on its spot now.
    number_there: Option<String>,
}

/// What a listing says of its first parcel; nothing while that one does not stand.
#[derive(Debug, Default)]
struct First {
    pnu: Option<String>,
    point: Option<(f64, f64)>,
    address: Option<String>,
    complex: Option<Complex>,
    zone_name: Option<String>,
}

impl Answer {
    /// The sites it is a lot of.
    fn sites(&self) -> &[Site] {
        match &self.sections.building_sites {
            Said::Given(sites) => sites,
            Said::None | Said::Untold => &[],
        }
    }

    fn area_m2(&self) -> Option<f64> {
        match &self.sections.land_register {
            Said::Given(register) => register.area_m2(),
            Said::None | Said::Untold => None,
        }
    }
}

impl Land {
    /// Whether its parcels are all of it.
    const fn whole(&self) -> bool {
        !self.missing && self.wide.is_empty()
    }

    /// The area of all of it when a site of it has more lots than an answer names: the site's own, with the parcels beside
    /// it and without those left out. None when it has two such sites of other lots: what both have is not told.
    fn wide_area_m2(&self) -> Option<f64> {
        let site = self.wide.first().filter(|_| !self.missing)?;
        let of_the_same = |other: &Site| {
            (&other.lots, other.lot_total, other.land_area_m2)
                == (&site.lots, site.lot_total, site.land_area_m2)
        };
        if !self.wide.iter().all(of_the_same) {
            return None;
        }
        // Every lot of a site tells of it, those its answer does not name too.
        let on_it = |answer: &Answer| {
            let sites = answer.sites();
            sites.iter().any(|one| one.register_pk == site.register_pk)
        };
        let beside = self.parcels.values().filter(|answer| !on_it(answer));
        let left_out = self.left_out.iter().filter_map(|(id, answer)| {
            let answer = answer.as_ref()?;
            let taken = !self.parcels.contains_key(id) && answer.stands() && on_it(answer);
            taken.then_some(answer)
        });
        let beside: f64 = beside.map(Answer::area_m2).sum::<Option<f64>>()?;
        let left_out: f64 = left_out.map(Answer::area_m2).sum::<Option<f64>>()?;
        Some(site.land_area_m2? + beside - left_out).filter(|area| *area > 0.0)
    }

    /// Takes what the listing says of its first parcel.
    fn first(&mut self) -> First {
        let first = self.first.as_ref().and_then(|id| self.parcels.get_mut(id));
        let Some(first) = first else {
            return First::default();
        };
        let zone_name = match &mut first.sections.land_use_plan {
            Said::Given(plan) => plan.main_zone.take().and_then(|zone| zone.zone_name),
            Said::None | Said::Untold => None,
        };
        let region = first.address.region.as_deref();
        First {
            pnu: Some(first.pnu.clone()),
            point: first.lon.zip(first.lat),
            address: region.map(|region| format!("{region} {}", first.address.lot)),
            complex: first.complex.take(),
            zone_name,
        }
    }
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
        .filter(|parcel| parcel.has_building == Some(true))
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
        .filter(|deal| ONE_PARCEL.contains(&deal.placed.as_str()))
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
        // One is enough; that there is none is said once every parcel says so.
        has_building: if parcels
            .iter()
            .any(|parcel| parcel.has_building == Some(true))
        {
            Some(true)
        } else {
            (!parcels.is_empty() && parcels.iter().all(|parcel| parcel.has_building.is_some()))
                .then_some(false)
        },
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
                Some(places) => places.parcel(&place_id, edition).await,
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
        let found = found.filter(Answer::stands);
        let (pnu, area_m2) = found.map_or((None, None), |answer| {
            let register = answer.sections.land_register.given();
            (Some(answer.pnu), register.and_then(|said| said.area_m2()))
        });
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

/// What `answer` says of its parcel, with the `units` on it.
fn said(answer: Answer, units: Vec<Unit>) -> Parcel {
    let known = |area: Option<f64>| area.filter(|area| *area > 0.0);
    let text = |text: Option<String>| text.filter(|text| !text.trim().is_empty());
    let says = answer.sections;
    let has_building = match &says.buildings {
        Said::Given(register) => Some(!register.buildings.is_empty()),
        Said::None => Some(false),
        Said::Untold => None,
    };
    let (site, buildings) = says
        .buildings
        .given()
        .map_or((None, Vec::new()), |said| (said.site, said.buildings));
    let buildings = buildings.into_iter().map(|building| {
        let of = Told {
            area_m2: known(building.floor_area_m2),
            built_year: building.built_year,
            is_annex: Some(building.is_annex),
            ..Told::default()
        };
        (building.register_pk, of)
    });
    let units = units.into_iter().map(|unit| {
        let dong = text(unit.dong_name);
        let of = Told {
            area_m2: known(unit.exclusive_area_m2),
            unit_name: text(unit.ho_name).map(|ho| {
                dong.as_ref()
                    .map_or_else(|| ho.clone(), |dong| format!("{dong} {ho}"))
            }),
            building_name: dong,
            floor_label: text(unit.floor_label),
            ..Told::default()
        };
        (unit.id, of)
    });
    let told = buildings.chain(units).collect();
    let register = says.land_register.given();
    let zones = says.land_use_plan.given().map(|plan| plan.zones);
    let zones: BTreeSet<String> = zones
        .into_iter()
        .flatten()
        .filter(|zone| zone.inclusion == "포함")
        .map(|zone| zone.zone_code)
        .collect();
    Parcel {
        land_category_code: register
            .as_ref()
            .and_then(|said| CATEGORY.get(said.land_category.as_deref()?.trim()).cloned()),
        area_m2: register.and_then(|said| said.area_m2()),
        zone_codes: zones.into_iter().collect(),
        price_per_m2: says.official_price.given().map(|said| said.price_per_m2),
        last_trade_month: says
            .deals
            .given()
            .and_then(|deals| last_trade_month(&deals.records)),
        has_building,
        site_floor_area_m2: site.and_then(|site| site.floor_area_m2),
        told,
    }
}

impl Places {
    /// The land of a listing that says `fields`.
    async fn land(&self, fields: &Fields, edition: &Edition) -> anyhow::Result<Land> {
        let mut land = Land {
            stands: true,
            ..Land::default()
        };
        let builds = lines(fields, "spaces").next().is_some();
        for id in excluded(fields).filter(|_| builds) {
            let answer = self.parcel(id, edition).await?;
            let id = answer.as_ref().map_or(id, Answer::of).to_owned();
            land.left_out.insert(id, answer);
        }
        let mut lots = BTreeSet::new();
        for (at, parcel) in lines(fields, "parcels").enumerate() {
            let Some(place_id) = parcel.get("place_id").and_then(Value::as_str) else {
                land.missing = true;
                land.now_at.push(None);
                continue;
            };
            let answer = self.parcel(place_id, edition).await?;
            let now_at = answer
                .as_ref()
                .map_or(place_id, |answer| answer.place_id.as_str());
            land.now_at.push(Some(now_at.to_owned()));
            match answer {
                Some(answer) if answer.stands() => {
                    if at == 0 {
                        land.first = Some(answer.place_id.clone());
                    }
                    if builds {
                        land.missing |= matches!(answer.sections.building_sites, Said::Untold);
                        for site in answer.sites() {
                            land.missing |= !site.shows_all() && !site.is_wide();
                            lots.extend(site.standing().map(str::to_owned));
                        }
                        land.wide
                            .extend(answer.sites().iter().filter(|site| site.is_wide()).cloned());
                    }
                    land.parcels.insert(answer.place_id.clone(), answer);
                }
                ended => {
                    land.missing = true;
                    land.stands = false;
                    if at == 0 {
                        let there = ended.filter(|there| there.instead_of.is_some());
                        land.number_there = there.map(|there| there.pnu);
                    }
                }
            }
        }
        let others = lots
            .into_iter()
            .filter(|lot| !land.left_out.contains_key(lot) && !land.parcels.contains_key(lot))
            .collect::<Vec<_>>();
        let others: Vec<Option<Answer>> = stream::iter(others)
            .map(|lot| async move { self.parcel(&lot, edition).await })
            .buffer_unordered(AT_ONCE)
            .try_collect()
            .await?;
        for answer in others {
            match answer.filter(Answer::stands) {
                Some(answer) => {
                    land.parcels.insert(answer.place_id.clone(), answer);
                }
                None => land.missing = true,
            }
        }
        Ok(land)
    }

    /// The units of the buildings on the parcel `asked` names, a number or an id.
    async fn units(&self, asked: &str, edition: &Edition) -> anyhow::Result<Vec<Unit>> {
        let path = format!("/v1/parcels/{asked}/units");
        let units = self.read::<Said<Vec<Unit>>>(&path, edition).await?;
        Ok(units.and_then(Said::given).unwrap_or_default())
    }

    /// The ids of the units the register names at the parcel `pnu`.
    ///
    /// # Errors
    /// The data API did not answer.
    pub async fn unit_ids(&self, pnu: &str) -> anyhow::Result<BTreeSet<String>> {
        let units = self.units(pnu, &Edition::new()).await?;
        Ok(units.into_iter().map(|unit| unit.id).collect())
    }
}

/// Reads the values of the listing `listing_id` and writes them on its row, unless it changed meanwhile or is over.
///
/// # Errors
/// The data API did not answer, or not all of one edition, or the store refuses the read or the write.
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
    let mut land = places.land(&fields, edition).await?;
    let first = land.first();
    let (all_named, wide_area_m2) = (land.whole(), land.wide_area_m2());
    let (complex_id, complex_name) = first
        .complex
        .map(|complex| (complex.complex_id, complex.name))
        .unzip();
    let offers_a_unit = lines(&fields, "spaces").any(|space| space.contains_key("unit_id"));
    let parcels: Vec<Parcel> = stream::iter(land.parcels)
        .map(|(id, answer)| async move {
            let units = if offers_a_unit {
                places.units(&id, edition).await?
            } else {
                Vec::new()
            };
            anyhow::Ok(said(answer, units))
        })
        .buffered(AT_ONCE)
        .try_collect()
        .await?;
    let offered = offered(&fields, &parcels);
    // No parcel of it is missing, nor left out by its lister.
    let whole = all_named && !fields.contains_key("excluded_place_ids");
    let site = whole_site(&offered, &parcels).filter(|_| whole);
    let offer = offer(&offered, site);
    // One that never said is read as offering its land.
    let land_offered = fields.get("scope").is_none_or(|scope| scope == "all");
    let mut values = together(&parcels, all_named, land_offered);
    values.area_m2 = values
        .area_m2
        .or_else(|| wide_area_m2.filter(|_| land_offered));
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
             enclosing_complex_name = CASE WHEN $3 IS NULL THEN enclosing_complex_name ELSE $25 END, \
             place_reading = $19, place_edition = $23, place_read_at = now(), place_taken_at = NULL \
         WHERE listing_id = $1 AND version = $2"
    ))
    .bind(listing_id)
    .bind(version)
    .bind(first.pnu)
    .bind(first.point.map(|(lon, _)| lon))
    .bind(first.point.map(|(_, lat)| lat))
    .bind(values.land_category_codes)
    .bind(values.area_m2)
    .bind(values.zone_codes)
    .bind(values.price_per_m2)
    .bind(values.last_trade_month)
    .bind(values.has_building)
    .bind(first.address)
    .bind(offer.floor_area_m2)
    .bind(complex_id)
    .bind(first.zone_name)
    .bind(offer.built_year)
    .bind(offer.building_name)
    .bind(offer.floor_label)
    .bind(READING)
    .bind(land.stands)
    .bind(&land.now_at)
    .bind(&land.number_there)
    .bind(edition.get())
    .bind(offer.unit_name)
    .bind(complex_name)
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

/// [`read`]s the listings `which` names and, when the data API answers from an `edition`, the published ones read in another:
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
/// than the data API answers from now, or a day ago; one whose place has no point yet, an hour ago.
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
        last_trade_month, offer, offered, said, together, whole_site, Answer, Deal, Fields, Land,
        Offer, Parcel, Said, Told, Unit, Values, CATEGORY,
    };

    fn parcel(area_m2: Option<f64>, price_per_m2: Option<f64>) -> Parcel {
        Parcel {
            land_category_code: Some("08".to_owned()),
            area_m2,
            zone_codes: vec!["UQA430".to_owned()],
            price_per_m2,
            last_trade_month: Some(202_601),
            has_building: Some(false),
            ..Parcel::default()
        }
    }

    /// The data API's answer of a parcel whose sections are `sections`.
    fn answer(sections: &serde_json::Value) -> serde_json::Result<Answer> {
        serde_json::from_value(json!({
            "place_id": "p", "status": "standing", "pnu": "9999910100100010000",
            "address": { "region": "가동", "lot": "1" }, "lon": null, "lat": null, "complex": null,
            "sections": sections }))
    }

    #[test]
    fn a_parcel_is_what_its_sections_say_and_no_more() -> serde_json::Result<()> {
        let told = said(
            answer(&json!({
                "land_register": { "state": "given", "source": "토지특성",
                    "value": { "land_category": "전", "area_m2": 300.0 } },
                "land_use_plan": { "state": "given", "value": { "main_zone": null, "zones": [
                    { "zone_code": "UQA430", "inclusion": "포함" },
                    { "zone_code": "UQA001", "inclusion": "포함" },
                    { "zone_code": "UQA100", "inclusion": "저촉" }] } },
                "official_price": { "state": "given", "value": { "price_per_m2": 1000 } },
                "buildings": { "state": "given", "value": { "site": null, "buildings": [
                    { "register_pk": "9", "is_annex": false, "floor_area_m2": 0.0, "built_year": 2001 }] } },
                "deals": { "state": "withheld" } }))?,
            vec![Unit {
                id: "u".to_owned(),
                exclusive_area_m2: Some(84.5),
                floor_label: Some("7층".to_owned()),
                dong_name: Some("가동".to_owned()),
                ho_name: Some("701".to_owned()),
            }],
        );
        let building = Told {
            built_year: Some(2001),
            is_annex: Some(false),
            ..Told::default()
        };
        let unit = Told {
            area_m2: Some(84.5),
            building_name: Some("가동".to_owned()),
            floor_label: Some("7층".to_owned()),
            unit_name: Some("가동 701".to_owned()),
            ..Told::default()
        };
        assert_eq!(
            told,
            Parcel {
                land_category_code: Some("01".to_owned()),
                area_m2: Some(300.0),
                zone_codes: vec!["UQA001".to_owned(), "UQA430".to_owned()],
                price_per_m2: Some(1000.0),
                last_trade_month: None,
                has_building: Some(true),
                site_floor_area_m2: None,
                told: BTreeMap::from([("9".to_owned(), building), ("u".to_owned(), unit)]),
            }
        );
        Ok(())
    }

    #[test]
    fn a_source_that_says_nothing_is_told_from_one_not_read() -> serde_json::Result<()> {
        for (state, has_building) in [
            ("none", Some(false)),
            ("not_yet", None),
            ("withheld", None),
            ("a later word", None),
        ] {
            let told = said(
                answer(&json!({ "buildings": { "state": state } }))?,
                Vec::new(),
            );
            assert_eq!(told.has_building, has_building, "{state}");
            let plain = parcel(None, None);
            let both = together(&[plain, told], true, true);
            assert_eq!(both.has_building, has_building, "{state}");
        }
        let units: Said<Vec<Unit>> = serde_json::from_value(json!({ "state": "not_yet" }))?;
        assert!(units.given().is_none());
        Ok(())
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
            has_building: Some(true),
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
            has_building: Some(true),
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

    /// A site of 130 lots, of which an answer names one.
    #[test]
    fn a_site_of_more_lots_than_are_named_has_the_area_it_tells() -> serde_json::Result<()> {
        let site = |register_pk: &str, lot: &str, area_m2: Option<f64>| {
            json!({ "register_pk": register_pk, "lots": [{ "place_id": lot, "state": "live" }],
                "lot_total": 130, "land_area_m2": area_m2, "land_area_unknown_reason": null })
        };
        let lot = |area_m2: Option<f64>, sites: &serde_json::Value| {
            answer(&json!({
                "land_register": { "state": "given", "value": { "land_category": "대", "area_m2": area_m2 } },
                "building_sites": { "state": "given", "value": sites } }))
        };
        let wide = site("1", "a", Some(9000.0));
        let same = json!([wide, site("2", "a", Some(9000.0))]);
        let other = json!([wide, site("2", "b", Some(9000.0))]);
        let on_it = || lot(Some(100.0), &json!([wide]));
        for (listed, beside, left_out, area) in [
            (on_it()?, None, None, Some(9000.0)),
            (lot(None, &same)?, None, None, Some(9000.0)),
            (lot(Some(100.0), &other)?, None, None, None),
            (
                on_it()?,
                Some(lot(Some(50.0), &json!([]))?),
                None,
                Some(9050.0),
            ),
            (on_it()?, Some(lot(None, &json!([]))?), None, None),
            (on_it()?, None, Some(on_it()?), Some(8900.0)),
            (
                on_it()?,
                None,
                Some(lot(Some(50.0), &json!([]))?),
                Some(9000.0),
            ),
            (on_it()?, None, Some(lot(None, &json!([wide]))?), None),
        ] {
            let said = format!("{beside:?} {left_out:?}");
            let mut land = Land {
                wide: listed.sites().to_vec(),
                ..Land::default()
            };
            land.parcels.insert("listed".to_owned(), listed);
            let beside = beside.map(|answer| ("beside".to_owned(), answer));
            land.parcels.extend(beside);
            land.left_out.insert("out".to_owned(), left_out);
            assert!(!land.whole());
            assert_eq!(land.wide_area_m2(), area, "{said}");
            land.missing = true;
            assert_eq!(land.wide_area_m2(), None, "{said}");
        }
        Ok(())
    }

    #[test]
    fn a_trade_counts_when_it_stands_and_is_known_to_be_the_parcels() {
        let deal = |date: &str, cancelled, placed: &str| Deal {
            date: Some(date.to_owned()),
            cancelled: Some(cancelled),
            placed: placed.to_owned(),
        };
        let deals = [
            deal("2026-09-01", true, "exact"),
            deal("2026-08-01", false, "candidate"),
            deal("2026-07-01", false, "sole"),
            deal("2026-06-01", false, "linked"),
            deal("2025-01-01", false, "exact"),
        ];
        assert_eq!(last_trade_month(&deals), Some(202_607));
        assert_eq!(last_trade_month(&deals[3..]), Some(202_606));
        assert_eq!(last_trade_month(&[]), None);
    }

    #[test]
    fn a_land_category_has_its_code() {
        assert_eq!(CATEGORY.get("전").map(String::as_str), Some("01"));
        assert_eq!(CATEGORY.len(), 28);
    }
}
