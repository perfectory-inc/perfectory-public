//! `GET /v1/places/{place_id}/building-sites`: the land of every building that stands on a parcel, its 대지 and its
//! 부속지번 together. A building register names the parcels its building stands on; each parcel's own record keeps
//! its own area.
//!
//! The rule is one function ([`sites_of`]) over what this route reads of the served documents and the registry copy. A
//! document that could not be read is a 503, never a lot nobody knows of: whoever keeps the answer would keep a passing
//! failure.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use foundation_shared_kernel::pnu::is_pnu;
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{
    places::{legal_dong_of, parcel_of, registered_codes, registered_numbers, with_copy},
    search::Refusal,
    AppState,
};

/// The register that tells the plot of a whole site.
const RECAP: &str = "총괄표제부";
/// The served documents read, by the lane's kind; the parcel's own has none.
const SUB_PARCELS: Option<&str> = Some("sub-parcels");
const REGISTER_MASTERS: Option<&str> = Some("register-masters");
const PARCEL: Option<&str> = None;
/// Documents one request reads at once.
// shortcut: the documents' gateway counts this service as one visitor, so many large sites in ten seconds are refused
// (503); goes away when the documents carry the value themselves.
const READS_AT_ONCE: usize = 16;
/// One read of a document; a failed one is tried once more within the request's limit.
const READ_LIMIT: Duration = Duration::from_secs(1);

/// The buildings on a parcel with the land each stands on.
#[derive(Debug, Serialize, ToSchema)]
pub struct BuildingSites {
    /// The parcel's PNU today.
    pub pnu: String,
    /// The parcel's place.
    pub place_id: String,
    /// The parcel's own area by the land ledger (m²).
    pub area_m2: Option<f64>,
    /// One a building register that stands on this parcel and others; empty when none does.
    pub sites: Vec<BuildingSite>,
}

/// The land of one building register.
#[derive(Debug, Serialize, ToSchema)]
pub struct BuildingSite {
    /// The register (관리건축물대장PK).
    pub mgmt_key: Option<String>,
    /// The kind of register (`총괄표제부`, `일반건축물`, …).
    pub register_kind_name: Option<String>,
    /// The parcel the register is kept under (대지).
    pub site_pnu: Option<String>,
    /// The 대지 and the 부속지번, each parcel once, by today's PNUs.
    pub lots: Vec<SiteLot>,
    /// The area of the `live` lots together (m²); null with a reason when it is not whole.
    pub land_area_m2: Option<f64>,
    /// Why `land_area_m2` is null: `lot_unknown`, `lot_without_area`, `lot_without_pnu` or `truncated`.
    pub land_area_unknown_reason: Option<String>,
    /// The 대지면적 the 총괄표제부 writes (m²), to compare: neither is corrected by the other.
    pub register_plot_area_m2: Option<f64>,
}

/// One parcel of a building's land.
#[derive(Debug, Serialize, ToSchema)]
pub struct SiteLot {
    /// The parcel's PNU today.
    pub pnu: String,
    /// Its place, when the registry knows one.
    pub place_id: Option<String>,
    /// `site` (대지) or `attached` (부속지번).
    pub role: String,
    /// `live`; `gone` when an official record says it ended, so it counts for nothing; `unknown` with no record.
    pub state: String,
    /// What says it is gone: `registry` (the place registry) or `merger` (a 합병 of a parcel of the same building).
    pub gone_by: Option<String>,
    /// Its area by the land ledger (m²).
    pub area_m2: Option<f64>,
}

/// The land of every building that stands on a parcel.
///
/// # Errors
/// No such parcel standing today (404), or a document or the registry copy did not answer (503).
#[utoipa::path(
    get,
    path = "/v1/places/{place_id}/building-sites",
    security(()),
    params(("place_id" = String, Path, description = "A parcel's place id")),
    responses(
        (status = 200, description = "The buildings that stand on this parcel and others, with their land; none is an empty list", body = BuildingSites),
        (status = 404, description = "No such place, or not a parcel standing today"),
        (status = 503, description = "A document or the registry copy did not answer")
    )
)]
pub async fn building_sites(
    State(state): State<AppState>,
    Path(place_id): Path<String>,
) -> Result<Json<BuildingSites>, Refusal> {
    let asked = place_id.clone();
    let pnu = with_copy(&state, move |state, connection| {
        Ok(parcel_of(connection, state, &asked)?.map(|(pnu, _)| pnu))
    })
    .await?
    .ok_or_else(|| Refusal(StatusCode::NOT_FOUND, "no such parcel".to_owned()))?;

    let mut facts = links_of(&state.documents, &pnu)
        .await
        .map_err(|error| unread(&error))?;
    let numbers = facts.numbers(&pnu);
    let today = with_copy(&state, move |state, connection| {
        today_of(connection, state, &numbers)
    })
    .await?;
    facts.renumber(&today);
    let places: BTreeMap<String, String> = today
        .into_values()
        .map(|today| {
            if today.gone {
                facts.gone.insert(today.pnu.clone());
            }
            (today.pnu, today.place_id)
        })
        .collect();
    facts
        .read_lots(&state.documents, &pnu)
        .await
        .map_err(|error| unread(&error))?;

    let area_m2 = facts.lots.get(&pnu).and_then(ParcelDocument::area_m2);
    Ok(Json(BuildingSites {
        pnu,
        place_id,
        area_m2,
        sites: sites_of(&facts, &places),
    }))
}

fn unread(error: &anyhow::Error) -> Refusal {
    tracing::warn!(
        error = format!("{error:#}"),
        "a served document did not answer"
    );
    Refusal(
        StatusCode::SERVICE_UNAVAILABLE,
        "a parcel document is unavailable".to_owned(),
    )
}

/// The parcel lanes' served documents, read as any visitor reads them.
#[derive(Clone)]
pub struct Documents {
    client: reqwest::Client,
    base: Arc<str>,
}

impl Documents {
    /// The documents under `prefix` (`…/by-pnu/`) of `host`.
    pub fn open(host: &str, prefix: &str) -> anyhow::Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder()
                .user_agent("perfectory-data-api")
                .timeout(READ_LIMIT)
                .build()?,
            base: format!("{}{prefix}", host.trim_end_matches('/')).into(),
        })
    }

    /// The document of `pnu` in the lane of `kind`; none when the lane says it has none (404).
    async fn read<T: DeserializeOwned>(
        &self,
        kind: Option<&str>,
        pnu: &str,
    ) -> anyhow::Result<Option<T>> {
        // A lane's kind stands before `by-pnu` (r2-connections.contract.json `by_pnu_lane_rule`).
        let lane = kind.map_or_else(String::new, |kind| format!("/{kind}"));
        let base = self.base.replace("/by-pnu/", &format!("{lane}/by-pnu/"));
        let url = format!("{base}{pnu}");
        match self.once(&url).await {
            Ok(document) => Ok(document),
            Err(_) => self.once(&url).await,
        }
    }

    async fn once<T: DeserializeOwned>(&self, url: &str) -> anyhow::Result<Option<T>> {
        let answer = self.client.get(url).send().await?;
        if answer.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(answer.error_for_status()?.json().await?))
    }

    /// The documents of `pnus`, by PNU; a PNU without one is absent.
    async fn read_all<T: DeserializeOwned>(
        &self,
        kind: Option<&str>,
        pnus: BTreeSet<String>,
    ) -> anyhow::Result<BTreeMap<String, T>> {
        stream::iter(pnus)
            .map(|pnu| async move {
                let document = self.read(kind, &pnu).await?;
                anyhow::Ok(document.map(|document| (pnu, document)))
            })
            .buffer_unordered(READS_AT_ONCE)
            .try_filter_map(|read| async { Ok(read) })
            .try_collect()
            .await
    }
}

#[derive(Debug, Deserialize)]
struct SubParcelsDocument {
    sub_parcels: SubParcels,
}

#[derive(Debug, Deserialize)]
struct SubParcels {
    on_other_parcels: Vec<Entry>,
    on_other_total: usize,
    from_other_parcels: Vec<Entry>,
    from_other_total: usize,
}

#[derive(Debug, Deserialize)]
struct Entry {
    mgmt_key: Option<String>,
    register_kind_name: Option<String>,
    other_pnu: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ParcelDocument {
    characteristics: Option<Ledger>,
    forest_ledger: Option<Ledger>,
    transfer_history: Option<Vec<Transfer>>,
}

impl ParcelDocument {
    fn area_m2(&self) -> Option<f64> {
        [&self.characteristics, &self.forest_ledger]
            .into_iter()
            .flatten()
            .find_map(|ledger| ledger.area_m2.filter(|area| *area > 0.0))
    }
}

#[derive(Debug, Deserialize)]
struct Ledger {
    area_m2: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct Transfer {
    reason_code: Option<String>,
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RegisterMastersDocument {
    register_masters: RegisterMasters,
}

#[derive(Debug, Deserialize)]
struct RegisterMasters {
    records: Vec<RegisterMaster>,
}

#[derive(Debug, Deserialize)]
struct RegisterMaster {
    plot_area_m2: Option<String>,
}

/// One 부속지번 of a register.
#[derive(Debug)]
struct Link {
    mgmt_key: Option<String>,
    register_kind_name: Option<String>,
    site_pnu: Option<String>,
    attached_pnu: Option<String>,
}

/// What the land of a building is worked out from, all by today's PNUs.
#[derive(Debug, Default)]
struct Facts {
    links: Vec<Link>,
    /// The 대지 whose links were not all read.
    cut: BTreeSet<String>,
    /// The parcels the place registry says ended.
    gone: BTreeSet<String>,
    lots: BTreeMap<String, ParcelDocument>,
    recaps: BTreeMap<String, RegisterMastersDocument>,
}

/// The links of every register that stands on `pnu`: its own documents', and for a register kept under another 대지
/// that parcel's document too, which names the rest of the register. It goes no further than the register.
async fn links_of(documents: &Documents, pnu: &str) -> anyhow::Result<Facts> {
    let mut facts = Facts::default();
    let Some(own) = documents
        .read::<SubParcelsDocument>(SUB_PARCELS, pnu)
        .await?
        .map(|document| document.sub_parcels)
    else {
        return Ok(facts);
    };
    if own.on_other_total > own.on_other_parcels.len() {
        facts.cut.insert(pnu.to_owned());
    }
    let sites: BTreeSet<String> = own
        .from_other_parcels
        .iter()
        .filter_map(|entry| entry.other_pnu.clone())
        .collect();
    let of_sites: BTreeMap<String, SubParcelsDocument> =
        documents.read_all(SUB_PARCELS, sites.clone()).await?;
    for site in sites {
        let whole = of_sites.get(&site).is_some_and(|document| {
            document.sub_parcels.on_other_total <= document.sub_parcels.on_other_parcels.len()
        });
        // Registers missing from this parcel's own list are told on those that are in it: there is no other place.
        if !whole || own.from_other_total > own.from_other_parcels.len() {
            facts.cut.insert(site);
        }
    }
    let here: BTreeSet<(String, String)> = own
        .from_other_parcels
        .iter()
        .filter_map(|entry| Some((entry.other_pnu.clone()?, entry.mgmt_key.clone()?)))
        .collect();
    for (site, document) in of_sites {
        for entry in document.sub_parcels.on_other_parcels {
            let register = entry.mgmt_key.clone().map(|key| (site.clone(), key));
            if register.is_some_and(|register| here.contains(&register)) {
                facts.links.push(entry.on(&site));
            }
        }
    }
    facts
        .links
        .extend(own.on_other_parcels.into_iter().map(|entry| entry.on(pnu)));
    facts
        .links
        .extend(own.from_other_parcels.into_iter().map(|entry| Link {
            mgmt_key: entry.mgmt_key,
            register_kind_name: entry.register_kind_name,
            site_pnu: entry.other_pnu,
            attached_pnu: Some(pnu.to_owned()),
        }));
    Ok(facts)
}

impl Entry {
    /// The link of an entry read on its register's 대지.
    fn on(self, site: &str) -> Link {
        Link {
            mgmt_key: self.mgmt_key,
            register_kind_name: self.register_kind_name,
            site_pnu: Some(site.to_owned()),
            attached_pnu: self.other_pnu,
        }
    }
}

impl Facts {
    /// Every parcel the links name, once.
    fn pnus(&self) -> BTreeSet<&String> {
        self.links
            .iter()
            .flat_map(|link| [&link.site_pnu, &link.attached_pnu])
            .flatten()
            .collect()
    }

    fn numbers(&self, asked: &str) -> BTreeSet<String> {
        self.pnus()
            .into_iter()
            .cloned()
            .chain([asked.to_owned()])
            .collect()
    }

    /// The registers keep the numbers they were written with: each becomes the one its parcel has today.
    fn renumber(&mut self, today: &BTreeMap<String, Today>) {
        let turn = |pnu: &mut String| {
            if let Some(today) = today.get(pnu.as_str()) {
                pnu.clone_from(&today.pnu);
            }
        };
        for link in &mut self.links {
            [&mut link.site_pnu, &mut link.attached_pnu]
                .into_iter()
                .flatten()
                .for_each(turn);
        }
        self.cut = std::mem::take(&mut self.cut)
            .into_iter()
            .map(|mut pnu| {
                turn(&mut pnu);
                pnu
            })
            .collect();
    }

    /// Reads the parcels' own documents, and the 총괄표제부 where a link's register is one.
    async fn read_lots(&mut self, documents: &Documents, asked: &str) -> anyhow::Result<()> {
        let recapped: BTreeSet<String> = self
            .links
            .iter()
            .filter(|link| link.register_kind_name.as_deref() == Some(RECAP))
            .filter_map(|link| link.site_pnu.clone())
            .collect();
        (self.lots, self.recaps) = tokio::try_join!(
            documents.read_all(PARCEL, self.numbers(asked)),
            documents.read_all(REGISTER_MASTERS, recapped),
        )?;
        Ok(())
    }
}

/// What the registry says today of a PNU as some register wrote it.
#[derive(Debug, Clone)]
struct Today {
    pnu: String,
    place_id: String,
    gone: bool,
}

/// The parcels `numbers` name today, by the copy's one PNU-to-place rule ([`crate::places::lookup_of`]); a PNU that names
/// no place, or two, is absent.
fn today_of(
    connection: &duckdb::Connection,
    state: &AppState,
    numbers: &BTreeSet<String>,
) -> anyhow::Result<BTreeMap<String, Today>> {
    let mut found = held_today(connection, state, numbers)?;
    let unknown: Vec<&String> = numbers
        .iter()
        .filter(|pnu| is_pnu(pnu) && !found.contains_key(*pnu))
        .collect();
    if unknown.is_empty() {
        return Ok(found);
    }
    let dongs: Vec<&str> = unknown.iter().map(|pnu| legal_dong_of(pnu)).collect();
    let codes = registered_codes(connection, state, &dongs)?;
    let others: Vec<(&String, Vec<String>)> = unknown
        .into_iter()
        .map(|pnu| (pnu, registered_numbers(pnu, &codes)))
        .collect();
    let held = held_today(
        connection,
        state,
        &others
            .iter()
            .flat_map(|(_, others)| others)
            .cloned()
            .collect(),
    )?;
    for (pnu, others) in others {
        let mut lots = others.iter().filter_map(|other| held.get(other));
        let Some(today) = lots.next() else { continue };
        if lots.all(|lot| lot.place_id == today.place_id) {
            found.insert(pnu.clone(), today.clone());
        }
    }
    Ok(found)
}

/// The parcels that have or had one of `numbers`, by the number.
fn held_today(
    connection: &duckdb::Connection,
    state: &AppState,
    numbers: &BTreeSet<String>,
) -> anyhow::Result<BTreeMap<String, Today>> {
    // One read for all of them; only digits are written into it.
    let asked: Vec<String> = numbers
        .iter()
        .filter(|pnu| is_pnu(pnu))
        .map(|pnu| format!("'{pnu}'"))
        .collect();
    if asked.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut statement = connection.prepare(&format!(
        "SELECT codes.pnu, codes.place_id, \
                CASE WHEN places.status = ?1 THEN places.current_code END, \
                coalesce(places.status = 'historic', false) \
         FROM {} AS codes LEFT JOIN {} AS places ON places.place_id = codes.place_id AND places.unit = ?2 \
         WHERE codes.pnu IN ({})",
        state.places.codes_table,
        state.places.current_table,
        asked.join(", ")
    ))?;
    let rows = statement.query_map(
        [state.parcel_status.as_ref(), state.parcel_unit.as_ref()],
        |row| {
            let written: String = row.get(0)?;
            let today = Today {
                pnu: row
                    .get::<_, Option<String>>(2)?
                    .unwrap_or_else(|| written.clone()),
                place_id: row.get(1)?,
                gone: row.get(3)?,
            };
            Ok((written, today))
        },
    )?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The land of each register of `facts`: its 대지 and the 부속지번 it names, each parcel once, and their area. By the
/// register and its 대지, those without one last; `places` are the parcels' places by PNU.
///
/// The one definition. A merged parcel is part of another one already, so it counts for nothing. That is all a sentence
/// is read for: no history is linked by it. A parcel no record explains leaves the area empty, never short.
fn sites_of(facts: &Facts, places: &BTreeMap<String, String>) -> Vec<BuildingSite> {
    let mut registers: BTreeMap<_, Vec<&Link>> = BTreeMap::new();
    for link in &facts.links {
        let (key, site) = (&link.mgmt_key, &link.site_pnu);
        let register = (key.is_none(), key, site.is_none(), site);
        registers.entry(register).or_default().push(link);
    }
    registers
        .into_values()
        .filter_map(|links| site_of(facts, &links, places))
        .collect()
}

/// The land of the one register `links` are of, if they name a parcel.
fn site_of(
    facts: &Facts,
    links: &[&Link],
    places: &BTreeMap<String, String>,
) -> Option<BuildingSite> {
    let site = links.first()?.site_pnu.as_deref();
    let attached: BTreeSet<&str> = links
        .iter()
        .filter_map(|link| link.attached_pnu.as_deref())
        .filter(|pnu| Some(*pnu) != site)
        .collect();
    let named: Vec<(&str, &str)> = site
        .map(|pnu| (pnu, "site"))
        .into_iter()
        .chain(attached.into_iter().map(|pnu| (pnu, "attached")))
        .collect();
    let merged: BTreeSet<String> = named
        .iter()
        .flat_map(|(pnu, _)| facts.merged_into(pnu))
        .collect();
    let lots: Vec<SiteLot> = named
        .into_iter()
        .map(|(pnu, role)| {
            let (state, gone_by) = if facts.lots.contains_key(pnu) {
                ("live", None)
            } else if facts.gone.contains(pnu) {
                ("gone", Some("registry"))
            } else if merged.contains(pnu) {
                ("gone", Some("merger"))
            } else {
                ("unknown", None)
            };
            SiteLot {
                pnu: pnu.to_owned(),
                place_id: places.get(pnu).cloned(),
                role: role.to_owned(),
                state: state.to_owned(),
                gone_by: gone_by.map(str::to_owned),
                area_m2: facts
                    .lots
                    .get(pnu)
                    .and_then(ParcelDocument::area_m2)
                    .and_then(told),
            }
        })
        .collect();
    if lots.is_empty() {
        return None;
    }
    let unnamed = |link: &&Link| link.site_pnu.is_none() || link.attached_pnu.is_none();
    let reason = if site.is_some_and(|pnu| facts.cut.contains(pnu)) {
        Some("truncated")
    } else if links.iter().any(unnamed) {
        Some("lot_without_pnu")
    } else if lots.iter().any(|lot| lot.state == "unknown") {
        Some("lot_unknown")
    } else if lots
        .iter()
        .any(|lot| lot.state == "live" && lot.area_m2.is_none())
    {
        Some("lot_without_area")
    } else {
        None
    };
    let whole = lots.iter().filter_map(|lot| lot.area_m2).map(thousandths);
    let kind = links
        .iter()
        .filter_map(|link| link.register_kind_name.as_deref())
        .min();
    Some(BuildingSite {
        mgmt_key: links.first()?.mgmt_key.clone(),
        register_kind_name: kind.map(str::to_owned),
        site_pnu: site.map(str::to_owned),
        land_area_m2: whole
            .reduce(|sum, area| sum + area)
            .filter(|_| reason.is_none())
            .map(|sum| sum / 1000.0),
        land_area_unknown_reason: reason.map(str::to_owned),
        register_plot_area_m2: site
            .filter(|_| kind == Some(RECAP))
            .and_then(|pnu| facts.plot_of(pnu)),
        lots,
    })
}

/// An area in whole thousandths of a square metre: what the ledgers write is told to those, and a sum of them is exact.
fn thousandths(area_m2: f64) -> f64 {
    (area_m2 * 1000.0).round()
}

/// An area as it is told, when it is one.
fn told(area_m2: f64) -> Option<f64> {
    let area = thousandths(area_m2);
    (area > 0.0).then_some(area / 1000.0)
}

impl Facts {
    /// The parcels the 합병 sentences of the standing parcel `pnu` name, in its own 법정동 ("12-3, 산 4번과 합병"); one
    /// of another form names none.
    fn merged_into<'a>(&'a self, pnu: &'a str) -> impl Iterator<Item = String> + 'a {
        self.lots
            .get(pnu)
            .and_then(|document| document.transfer_history.as_deref())
            .unwrap_or_default()
            .iter()
            .filter(|transfer| transfer.reason_code.as_deref() == Some("30"))
            .filter_map(|transfer| transfer.reason.as_deref()?.trim().strip_suffix("번과 합병"))
            .flat_map(|numbers| numbers.split(','))
            .filter_map(|number| numbered(legal_dong_of(pnu), number.trim()))
    }

    /// The plot area the 총괄표제부 on `site` writes. It is told by its parcel, so two on one parcel name neither.
    fn plot_of(&self, site: &str) -> Option<f64> {
        let [record] = self.recaps.get(site)?.register_masters.records.as_slice() else {
            return None;
        };
        told(record.plot_area_m2.as_deref()?.trim().parse().ok()?)
    }
}

/// The PNU of the lot written `number` ("12-3", "산 4") in the 법정동 `dong`.
fn numbered(dong: &str, number: &str) -> Option<String> {
    let (ledger, number) = number
        .strip_prefix('산')
        .map_or(('1', number), |rest| ('2', rest));
    let number = number.strip_prefix(' ').unwrap_or(number);
    let (main, sub) = number.split_once('-').unwrap_or((number, "0"));
    [main, sub]
        .iter()
        .all(|part| (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("{dong}{ledger}{main:0>4}{sub:0>4}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DONG: &str = "9999910101";

    /// The parcel of 본번 `main` in a synthetic 동.
    fn lot(main: u32) -> String {
        format!("{DONG}1{main:04}0000")
    }

    /// The register `key` under the 대지 `site` names `attached`.
    fn link(key: &str, site: Option<u32>, attached: Option<u32>) -> Link {
        Link {
            mgmt_key: Some(key.to_owned()),
            register_kind_name: Some(RECAP.to_owned()),
            site_pnu: site.map(lot),
            attached_pnu: attached.map(lot),
        }
    }

    /// A parcel standing today, its area by the land ledger and the sentences of its 합병.
    fn standing(main: u32, area_m2: f64, merged: &[&str]) -> (String, ParcelDocument) {
        let merged = merged.iter().map(|reason| Transfer {
            reason_code: Some("30".to_owned()),
            reason: Some((*reason).to_owned()),
        });
        let document = ParcelDocument {
            characteristics: Some(Ledger {
                area_m2: Some(area_m2),
            }),
            forest_ledger: None,
            transfer_history: Some(merged.collect()),
        };
        (lot(main), document)
    }

    /// Each register of `facts`: its lots' numbers and states, its area, and why there is none.
    fn sites(facts: &Facts) -> Vec<(Vec<String>, Option<f64>, Option<String>)> {
        sites_of(facts, &BTreeMap::new())
            .into_iter()
            .map(|site| {
                let lots = site.lots.iter().map(|lot| {
                    let by = lot.gone_by.as_deref().unwrap_or("-");
                    format!("{} {} {} {by}", &lot.pnu[10..], lot.role, lot.state)
                });
                (
                    lots.collect(),
                    site.land_area_m2,
                    site.land_area_unknown_reason,
                )
            })
            .collect()
    }

    #[test]
    fn a_register_counts_each_of_its_parcels_once_and_exactly() {
        let facts = Facts {
            links: vec![
                link("K1", Some(5), Some(2)),
                link("K1", Some(5), Some(1)),
                link("K1", Some(5), Some(2)),
                link("K1", Some(5), Some(5)),
            ],
            lots: [
                standing(5, 0.1, &[]),
                standing(1, 0.2, &[]),
                standing(2, 0.4, &[]),
            ]
            .into(),
            ..Facts::default()
        };
        let lots = [
            "100050000 site live -",
            "100010000 attached live -",
            "100020000 attached live -",
        ];
        assert_eq!(
            sites(&facts),
            [(lots.map(str::to_owned).to_vec(), Some(0.7), None)]
        );
    }

    /// A sentence takes the lots it names out of its own register, where their number is of its own 동, and no other.
    #[test]
    fn a_merged_parcel_counts_for_nothing_in_the_register_it_was_merged_in() {
        let said = |sentence: &str, named: &str| {
            let facts = Facts {
                links: vec![
                    Link {
                        attached_pnu: Some(format!("{DONG}{named}")),
                        ..link("K1", Some(1), None)
                    },
                    Link {
                        attached_pnu: Some(format!("{DONG}{named}")),
                        ..link("K2", Some(2), None)
                    },
                ],
                lots: [standing(1, 10.0, &[sentence]), standing(2, 5.0, &[])].into(),
                ..Facts::default()
            };
            let [(first, area, _), (second, _, unknown)] = &sites(&facts)[..] else {
                panic!("two registers");
            };
            assert_eq!(second[1], format!("{named} attached unknown -"));
            assert_eq!(unknown.as_deref(), Some("lot_unknown"));
            (first[1] == format!("{named} attached gone merger")).then_some(*area)
        };
        for (sentence, named) in [
            ("4번과 합병", "100040000"),
            (" 12-3, 산 4번과 합병 ", "100120003"),
            ("12-3, 산 4번과 합병", "200040000"),
            ("12-3 ,산4 번과 합병", "200040000"),
        ] {
            assert_eq!(said(sentence, named), Some(Some(10.0)), "{sentence}");
        }
        for (sentence, named) in [
            ("4번에서 분할", "100040000"),
            ("4번과 합병되어 말소", "100040000"),
            ("산 4번과 합병", "100040000"),
            ("4-1번과 합병", "100040000"),
            ("12345번과 합병", "123450000"),
            ("4-번과 합병", "100040000"),
        ] {
            assert_eq!(said(sentence, named), None, "{sentence}");
        }
    }

    #[test]
    fn an_area_that_is_not_whole_is_told_by_its_first_reason() {
        let mut facts = Facts {
            links: vec![
                link("K1", Some(1), Some(2)),
                link("K1", Some(1), Some(3)),
                link("K1", Some(1), None),
            ],
            cut: [lot(1)].into(),
            lots: [standing(1, 10.0, &[]), standing(2, 0.0, &[])].into(),
            ..Facts::default()
        };
        let mut reason = |change: fn(&mut Facts)| {
            change(&mut facts);
            let (_, area, reason) = sites(&facts).remove(0);
            (area, reason.unwrap_or_default())
        };
        assert_eq!(reason(|_| ()), (None, "truncated".to_owned()));
        assert_eq!(
            reason(|facts| facts.cut.clear()),
            (None, "lot_without_pnu".to_owned())
        );
        assert_eq!(
            reason(|facts| drop(facts.links.pop())),
            (None, "lot_unknown".to_owned())
        );
        assert_eq!(
            reason(|facts| drop(facts.gone.insert(lot(3)))),
            (None, "lot_without_area".to_owned())
        );
        assert_eq!(
            reason(|facts| facts.lots.extend([standing(2, 2.5, &[])])),
            (Some(12.5), String::new())
        );
    }

    #[test]
    fn registers_stand_by_their_key_and_one_that_names_no_parcel_is_left_out() {
        let nameless = Link {
            mgmt_key: None,
            ..link("", Some(9), Some(8))
        };
        let facts = Facts {
            links: vec![
                nameless,
                link("K2", None, Some(7)),
                link("K2", Some(1), Some(6)),
                link("K1", None, None),
                link("K1", Some(2), Some(5)),
            ],
            ..Facts::default()
        };
        let first: Vec<String> = sites(&facts)
            .into_iter()
            .map(|(mut lots, ..)| lots.remove(0))
            .collect();
        assert_eq!(
            first,
            [
                "100020000 site unknown -",
                "100010000 site unknown -",
                "100070000 attached unknown -",
                "100090000 site unknown -",
            ]
        );
    }

    #[test]
    fn the_plot_of_the_only_recap_on_a_parcel_is_told_beside() {
        let plot = |written: &[Option<&str>], kind: &str| {
            let records = written.iter().map(|area| RegisterMaster {
                plot_area_m2: area.map(str::to_owned),
            });
            let recap = RegisterMastersDocument {
                register_masters: RegisterMasters {
                    records: records.collect(),
                },
            };
            let facts = Facts {
                links: vec![Link {
                    register_kind_name: Some(kind.to_owned()),
                    ..link("K1", Some(1), Some(2))
                }],
                recaps: [(lot(1), recap)].into(),
                ..Facts::default()
            };
            sites_of(&facts, &BTreeMap::new())[0].register_plot_area_m2
        };
        assert_eq!(plot(&[Some("160.05")], RECAP), Some(160.05));
        assert_eq!(plot(&[Some("160.05")], "일반건축물"), None);
        assert_eq!(plot(&[Some("160.05"), None], RECAP), None);
        for none in [None, Some("0.00"), Some(""), Some("미상")] {
            assert_eq!(plot(&[none], RECAP), None, "{none:?}");
        }
    }
}
