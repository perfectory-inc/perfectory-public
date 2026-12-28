//! `GET /v1/places/{place_id}/building-sites`: the land of every building that stands on a parcel, its 대지 and its
//! 부속지번 together. A building register names the parcels its building stands on; each parcel's own record keeps
//! its own area.
//!
//! The rule is one SQL file (`datasets/by-pnu/sub-parcels/building_site.sql`). This route reads what it needs of the
//! served documents and the registry copy, and runs it. A document that could not be read is a 503, never a lot
//! nobody knows of: whoever keeps the answer would keep a passing failure.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use anyhow::Context as _;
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
    places::{legal_dong_of, place_of, registered_codes, registered_numbers, with_copy},
    search::Refusal,
    AppState,
};

/// The one definition of a building's land.
const BUILDING_SITE: &str = include_str!("../../../datasets/by-pnu/sub-parcels/building_site.sql");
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
        Ok(place_of(connection, state, &asked)?
            .filter(|place| place.document.is_some())
            .and_then(|place| place.current_code))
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
    let sites = with_copy(&state, move |_, connection| {
        sites_of(connection, &facts, &places)
    })
    .await?;
    Ok(Json(BuildingSites {
        pnu,
        place_id,
        area_m2,
        sites,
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

/// What `building_site.sql` reads.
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

/// Runs the one definition over `facts`, on the request's own connection.
fn sites_of(
    connection: &duckdb::Connection,
    facts: &Facts,
    places: &BTreeMap<String, String>,
) -> anyhow::Result<Vec<BuildingSite>> {
    if facts.links.is_empty() {
        return Ok(Vec::new());
    }
    connection.execute_batch(
        "CREATE TEMP TABLE site_links (mgmt_key VARCHAR, register_kind_name VARCHAR, site_pnu VARCHAR, attached_pnu VARCHAR); \
         CREATE TEMP TABLE site_cut (site_pnu VARCHAR); \
         CREATE TEMP TABLE site_lots (pnu VARCHAR, live BOOLEAN, registry_gone BOOLEAN, area_m2 DECIMAL(18, 3)); \
         CREATE TEMP TABLE site_merges (pnu VARCHAR, reason VARCHAR); \
         CREATE TEMP TABLE site_recaps (site_pnu VARCHAR, plot_area_m2 DECIMAL(18, 3)); \
         BEGIN;",
    )?;
    let mut links = connection.prepare("INSERT INTO site_links VALUES (?, ?, ?, ?)")?;
    for link in &facts.links {
        links.execute(duckdb::params![
            link.mgmt_key,
            link.register_kind_name,
            link.site_pnu,
            link.attached_pnu
        ])?;
    }
    let mut cut = connection.prepare("INSERT INTO site_cut VALUES (?)")?;
    for pnu in &facts.cut {
        cut.execute([pnu])?;
    }
    let mut lots = connection.prepare("INSERT INTO site_lots VALUES (?, ?, ?, ?)")?;
    let mut merges = connection.prepare("INSERT INTO site_merges VALUES (?, ?)")?;
    for pnu in facts.pnus() {
        let document = facts.lots.get(pnu);
        lots.execute(duckdb::params![
            pnu,
            document.is_some(),
            facts.gone.contains(pnu),
            document.and_then(ParcelDocument::area_m2)
        ])?;
        for transfer in document
            .and_then(|document| document.transfer_history.as_deref())
            .unwrap_or_default()
        {
            if transfer.reason_code.as_deref() == Some("30") {
                merges.execute(duckdb::params![pnu, transfer.reason])?;
            }
        }
    }
    let mut recaps =
        connection.prepare("INSERT INTO site_recaps VALUES (?, TRY_CAST(? AS DECIMAL(18, 3)))")?;
    for (pnu, document) in &facts.recaps {
        for record in &document.register_masters.records {
            recaps.execute(duckdb::params![pnu, record.plot_area_m2])?;
        }
    }
    connection.execute_batch("COMMIT;")?;

    let mut statement = connection.prepare(BUILDING_SITE)?;
    let mut rows = statement.query([])?;
    let mut sites: Vec<BuildingSite> = Vec::new();
    while let Some(row) = rows.next()? {
        let site = BuildingSite {
            mgmt_key: row.get(0)?,
            register_kind_name: row.get(1)?,
            site_pnu: row.get(2)?,
            land_area_m2: row.get(3)?,
            land_area_unknown_reason: row.get(4)?,
            register_plot_area_m2: row.get(5)?,
            lots: Vec::new(),
        };
        // A register's rows come together.
        if !sites
            .last()
            .is_some_and(|last| last.mgmt_key == site.mgmt_key && last.site_pnu == site.site_pnu)
        {
            sites.push(site);
        }
        let pnu: String = row.get(6)?;
        sites.last_mut().context("no site")?.lots.push(SiteLot {
            place_id: places.get(&pnu).cloned(),
            pnu,
            role: row.get(7)?,
            state: row.get(8)?,
            gone_by: row.get(9)?,
            area_m2: row.get(10)?,
        });
    }
    Ok(sites)
}
