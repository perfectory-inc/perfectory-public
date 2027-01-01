//! Where a listing is: each parcel it names asked of the data API's `GET /v1/places:lookup`, the one lookup of the place
//! registry, and written with it as its `place_id`.
//!
//! A parcel number is turned into its place here, as a listing is written and as one is asked for ([`Places::at`]): past
//! this door listings are found, told apart and joined by place alone.
//!
//! A write asks once, briefly ([`ON_WRITE`]), and holds no connection to the store while it does: a parcel no place had
//! is written with the reason `no_place_id`, and one not answered in time with `pending`. [`ask_again`] asks in the
//! background for every listing whose newest version waits, and writes what it learns as its next version (`place`, by
//! the service itself), what is out and what is being changed as they were. The resolution is the data API's: nothing
//! here guesses a place.

pub mod values;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use foundation_shared_kernel::pnu::is_pnu;
use futures_util::future::join_all;
use reqwest::{header::LOCATION, StatusCode};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use service_shell::commit;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    audit::Actor,
    fields::{self, lines, lines_mut, Contract, Fields},
    listing::store::{self, commit_in, Write},
};

/// How long a write waits: a lookup takes milliseconds, and a save does not wait on a slow one; the background asks again.
pub(crate) const ON_WRITE: Duration = Duration::from_millis(300);
/// How long one who asks for the listings of a parcel waits for where it is.
const ON_READ: Duration = Duration::from_secs(2);
/// How often a parcel no place had is asked for again: the registry grows.
const NO_PLACE_AGAIN: Duration = Duration::from_hours(24);
/// The most parcels one listing asks for at once; the others wait for a later round.
const MOST_PARCELS: usize = 20;
/// The most listings one background round asks for.
const MOST_A_ROUND: usize = 100;
/// The data API did not answer yet.
const PENDING: &str = "pending";
/// No place ever had the number.
const NO_PLACE: &str = "no_place_id";

/// The hosts and paths of the parcels' served documents, and where the edition they are of is told.
const CONNECTIONS: &str = include_str!("../../../config/r2-connections.contract.json");

/// What the data API and the served documents say of a place.
pub struct Places {
    registry: service_shell::Inward,
    data_api: String,
    documents: reqwest::Client,
    parcels: String,
    buildings: String,
    /// The file that says which edition of the parcels every door answers from, and the header each answer names its in.
    edition_file: String,
    edition_header: String,
}

/// The edition of the parcels the answers of one reading are of, from the first that names one.
type Edition = OnceLock<String>;

/// What the lookup answered for one parcel number.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Found {
    Place(String),
    NoPlace,
    NotNow,
}

/// What the registry says of a place today.
#[derive(Debug, Deserialize)]
struct Place {
    #[serde(skip)]
    id: String,
    status: String,
    /// The place it became.
    redirect_to: Option<String>,
    /// The parcel standing on its spot, itself while it stands: where to look, and not the same land. None when the map
    /// draws none there.
    now_at: Option<String>,
    current_code: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
    enclosing_complex_id: Option<String>,
}

impl Place {
    /// The number of a parcel standing today.
    fn number(&self) -> Option<String> {
        self.current_code
            .clone()
            .filter(|_| self.status == "current")
    }
}

impl Places {
    /// The data API at `data_api`, and the served documents at `documents` (the edge contract's hosts when `None`).
    ///
    /// # Errors
    /// The edge contract names no such gateway, or the HTTP client cannot be built.
    pub fn new(data_api: &str, documents: Option<&str>) -> anyhow::Result<Self> {
        #[derive(Deserialize)]
        struct Connections {
            parcel_by_pnu_gateway: Gateway,
            building_by_pnu_gateway: Gateway,
            serving_edition: ServingEdition,
        }
        #[derive(Deserialize)]
        struct Gateway {
            public_hostname: String,
            request_path: RequestPath,
        }
        #[derive(Deserialize)]
        struct RequestPath {
            prefix: String,
        }
        #[derive(Deserialize)]
        struct ServingEdition {
            request_path: String,
            header: String,
        }
        let Connections {
            parcel_by_pnu_gateway: parcels,
            building_by_pnu_gateway: buildings,
            serving_edition,
        } = serde_json::from_str(CONNECTIONS)
            .context("config/r2-connections.contract.json names no by-PNU gateways or edition")?;
        let at = |gateway: &Gateway, path: &str| {
            let host = documents.map_or_else(
                || format!("https://{}", gateway.public_hostname),
                |documents| documents.trim_end_matches('/').to_owned(),
            );
            format!("{host}{path}")
        };
        let documents_client = service_shell::outward(crate::SERVICE, "api.perfectory.io")?
            .user_agent("perfectory-listing-api")
            .build()
            .context("the served documents' client")?;
        Ok(Self {
            // The lookup answers 303 with the place in Location: read, not followed.
            registry: service_shell::inward(crate::SERVICE, "data-api")?,
            documents: documents_client,
            data_api: data_api.trim_end_matches('/').to_owned(),
            edition_file: at(&parcels, &serving_edition.request_path),
            edition_header: serving_edition.header,
            parcels: at(&parcels, &parcels.request_path.prefix),
            buildings: at(&buildings, &buildings.request_path.prefix),
        })
    }

    /// `within` is how long who asks can wait, when that is less than the call's own time.
    async fn look_up(&self, pnu: &str, within: Option<Duration>) -> Found {
        let mut asked = self
            .registry
            .get(format!("{}/v1/places:lookup", self.data_api))
            .query(&[("pnu", pnu)]);
        if let Some(within) = within {
            asked = asked.timeout(within);
        }
        let response = match asked.send().await {
            Ok(response) => response,
            Err(error) => {
                tracing::info!(%error, "the data API did not answer a place lookup in time");
                return Found::NotNow;
            }
        };
        match response.status() {
            StatusCode::SEE_OTHER => response
                .headers()
                .get(LOCATION)
                .and_then(|location| location.to_str().ok())
                .and_then(|location| location.strip_prefix("/v1/places/"))
                .filter(|place| !place.is_empty() && !place.contains('/'))
                .map_or(Found::NotNow, |place| Found::Place(place.to_owned())),
            StatusCode::NOT_FOUND => Found::NoPlace,
            status => {
                tracing::info!(%status, "the data API refused a place lookup");
                Found::NotNow
            }
        }
    }

    /// What the land `pnu` names is now, as the registry says it (`current`, or `historic`: divided, merged or closed);
    /// [`NO_PLACE`] when no place ever had the number, [`PENDING`] when the data API did not answer.
    pub async fn standing(&self, pnu: &str) -> String {
        match self.look_up(pnu, None).await {
            Found::Place(id) => match self.today(&id, &Edition::new()).await {
                Ok(Some(place)) => place.status,
                Ok(None) | Err(_) => PENDING.to_owned(),
            },
            Found::NoPlace => NO_PLACE.to_owned(),
            Found::NotNow => PENDING.to_owned(),
        }
    }

    /// The places the listings at the parcel `pnu` are at: the one that has or had the number, and the one standing on
    /// its spot today. A listing keeps the first until its land is read again in a new edition of the parcels. None of a
    /// number no place ever had, and no answer when the data API gives none in time.
    pub(crate) async fn at(&self, pnu: &str) -> Option<Vec<String>> {
        let asked = async {
            match self.look_up(pnu, Some(ON_READ)).await {
                Found::Place(id) => {
                    let place = self.today(&id, &Edition::new()).await.ok()?;
                    let now_at = place.and_then(|place| place.now_at);
                    Some(now_at.into_iter().chain([id]).collect())
                }
                Found::NoPlace => Some(Vec::new()),
                Found::NotNow => None,
            }
        };
        tokio::time::timeout(ON_READ, asked).await.ok()?
    }

    /// The place `id` as it is today, or the one it became: the same land under another id. None when the registry has
    /// none.
    async fn today(&self, id: &str, edition: &Edition) -> anyhow::Result<Option<Place>> {
        let at = |id: &str| format!("{}/v1/places/{id}", self.data_api);
        let mut id = id.to_owned();
        let mut place: Option<Place> = self.read(self.registry.get(at(&id)), edition).await?;
        // One that became another leads to a place that stands or ended itself, as the data API follows it.
        if let Some(same) = place.as_ref().and_then(|place| place.redirect_to.clone()) {
            place = self.read(self.registry.get(at(&same)), edition).await?;
            id = same;
        }
        Ok(place.map(|place| Place { id, ..place }))
    }

    /// The edition of the parcels every door answers from now; none while there is none, or it is not told.
    async fn served(&self) -> Option<String> {
        #[derive(Deserialize)]
        struct Served {
            edition: String,
        }
        self.read::<Served>(self.documents.get(&self.edition_file), &Edition::new())
            .await
            .inspect_err(|error| {
                tracing::info!(
                    error = format!("{error:#}"),
                    "the edition of the parcels was not told"
                );
            })
            .ok()?
            .map(|served| served.edition)
    }

    /// The document `asked` for, of the same `edition` as those before it; none when there is none (404).
    async fn read<T: DeserializeOwned>(
        &self,
        asked: reqwest::RequestBuilder,
        edition: &Edition,
    ) -> anyhow::Result<Option<T>> {
        let answer = asked.send().await?;
        let named = answer.headers().get(&self.edition_header);
        if let Some(named) = named.and_then(|name| name.to_str().ok()) {
            let first = edition.get_or_init(|| named.to_owned());
            anyhow::ensure!(
                first == named,
                "one answer is of the parcels' edition {first} and another of {named}"
            );
        }
        if answer.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(answer.error_for_status()?.json().await?))
    }
}

/// Writes the place of each parcel of `fields`, the one `before` gave it kept: an edit that moves nothing changes none.
/// Without `places` every other waits for the background.
pub async fn on_write(places: Option<&Places>, fields: &mut Fields, before: Option<&Fields>) {
    let found = find(places, Some(ON_WRITE), unplaced(fields, before)).await;
    placed(fields, before, &found);
}

/// The parcels of `fields` that `before` gave no place.
pub(crate) fn unplaced(fields: &Fields, before: Option<&Fields>) -> BTreeSet<String> {
    let known = fields::places(before);
    lines(fields, "parcels")
        .filter_map(|parcel| parcel.get("pnu")?.as_str())
        .filter(|pnu| is_pnu(pnu) && !known.contains_key(*pnu))
        .map(str::to_owned)
        .collect()
}

/// What the lookup answers for the first [`MOST_PARCELS`] of `parcels`, each waited for as [`Places::look_up`] says.
pub(crate) async fn find(
    places: Option<&Places>,
    within: Option<Duration>,
    parcels: BTreeSet<String>,
) -> BTreeMap<String, Found> {
    let Some(places) = places else {
        return BTreeMap::new();
    };
    let asked = parcels.into_iter().take(MOST_PARCELS).map(|pnu| async {
        let found = places.look_up(&pnu, within).await;
        (pnu, found)
    });
    join_all(asked).await.into_iter().collect()
}

/// Writes the place of each parcel of `fields`: the one `before` gave it, or what was `found`.
pub(crate) fn placed(
    fields: &mut Fields,
    before: Option<&Fields>,
    found: &BTreeMap<String, Found>,
) {
    let known = fields::places(before);
    for parcel in lines_mut(fields, "parcels") {
        let pnu = parcel
            .get("pnu")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (name, said) = match (known.get(pnu), found.get(pnu)) {
            (Some(place), _) | (None, Some(Found::Place(place))) => ("place_id", json!(place)),
            (None, Some(Found::NoPlace)) => ("place_unresolved_reason", json!(NO_PLACE)),
            (None, Some(Found::NotNow) | None) => ("place_unresolved_reason", json!(PENDING)),
        };
        parcel.remove("place_unresolved_reason");
        parcel.insert(name.to_owned(), said);
    }
}

/// Whether a parcel of `fields` is to be asked for now, last asked at `asked`.
fn waits(fields: &Fields, asked: Option<Instant>) -> bool {
    lines(fields, "parcels").any(|parcel| {
        !parcel.contains_key("place_id")
            && (parcel
                .get("place_unresolved_reason")
                .is_none_or(|reason| reason != NO_PLACE)
                || asked.is_none_or(|at| at.elapsed() >= NO_PLACE_AGAIN))
    })
}

/// Asks again for the listings whose newest version waits for a place, and writes what it learns.
///
/// The longest unasked go first. `asked` holds when each was last asked, across rounds. Answers how many got a new version.
///
/// # Errors
/// The store refuses a read or a write.
pub async fn ask_again(
    pool: &PgPool,
    contract: &Contract,
    places: &Places,
    asked: &mut BTreeMap<Uuid, Instant>,
) -> anyhow::Result<usize> {
    let mut waiting: Vec<(Uuid, i32, i32)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT l.listing_id, \
                jsonb_array_length(jsonb_path_query_array(v.body, '$.parcels[*] ? (!exists(@.place_id))')), \
                jsonb_array_length(jsonb_path_query_array(v.body, \
                    '$.parcels[*] ? (@.place_unresolved_reason == \"{NO_PLACE}\")')) \
         FROM listing.listing l JOIN listing.listing_version v USING (listing_id, version) \
         WHERE NOT (l.publication = 'closed' AND l.revision = 'none') \
           AND v.body->'parcels' @? '$[*] ? (!exists(@.place_id))' ORDER BY l.listing_id"
    )))
    .fetch_all(pool)
    .await?;
    // Said even when there is none: nothing else counts those of a listing that is not out. The rest wait for an answer.
    tracing::info!(
        parcels = waiting.iter().map(|(_, parcels, _)| parcels).sum::<i32>(),
        no_place_id = waiting.iter().map(|(_, _, nowhere)| nowhere).sum::<i32>(),
        listings = waiting.len(),
        "parcels without a place"
    );
    waiting.sort_by_key(|(listing_id, ..)| asked.get(listing_id).copied());
    let (mut round, mut written) = (0, 0);
    for (listing_id, ..) in waiting {
        if round == MOST_A_ROUND {
            break;
        }
        let mut reads = pool.acquire().await?;
        let listing = store::load(&mut reads, listing_id).await?;
        drop(reads);
        let Some(listing) =
            listing.filter(|listing| waits(&listing.body, asked.get(&listing_id).copied()))
        else {
            continue;
        };
        round += 1;
        asked.insert(listing_id, Instant::now());
        let mut body = listing.body.clone();
        let before = Some(&listing.body);
        let found = find(Some(places), None, unplaced(&body, before)).await;
        placed(&mut body, before, &found);
        if body == listing.body {
            continue;
        }
        let mut tx = pool.begin().await?;
        // Another write meanwhile placed it or moved it: the next round sees that version.
        if store::load_to_write(&mut tx, listing_id).await?.as_ref() != Some(&listing) {
            continue;
        }
        // Who reads a listing is told when a person changed it, so its `updated_at` stays.
        let next = listing.next((listing.state.publication, listing.state.revision), body);
        let write = Write {
            action: "place",
            actor: Some(Actor::System),
            member: None,
            written_as: "system",
            beside: None,
        };
        commit_in(&mut tx, contract, Some(&listing), &next, &write).await?;
        commit(tx).await?;
        written += 1;
    }
    Ok(written)
}

/// [`ask_again`] every five minutes.
pub(crate) async fn keep(state: crate::AppState) {
    let Some(places) = state.places.clone() else {
        return;
    };
    let mut every = tokio::time::interval(Duration::from_secs(300));
    let mut asked = BTreeMap::new();
    loop {
        every.tick().await;
        match ask_again(&state.pool, &state.contract, &places, &mut asked).await {
            Ok(0) => {}
            Ok(written) => tracing::info!(written, "waiting listings were placed"),
            Err(error) => tracing::error!(
                error = format!("{error:#}"),
                "the waiting listings were not asked for again"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use serde_json::{json, Value};

    use super::{waits, Fields};

    #[test]
    fn a_listing_waits_while_a_parcel_has_no_place_and_no_place_is_asked_daily() {
        let fields = |parcels: Value| Fields::from_iter([("parcels".to_owned(), parcels)]);
        let placed = fields(json!([{ "pnu": "1", "place_id": "p" }]));
        assert!(!waits(&placed, None));
        let pending = fields(json!([{ "pnu": "1", "place_id": "p" },
            { "pnu": "2", "place_unresolved_reason": "pending" }]));
        assert!(waits(&pending, Some(Instant::now())));
        let nowhere = fields(json!([{ "pnu": "1", "place_unresolved_reason": "no_place_id" }]));
        assert!(waits(&nowhere, None), "never asked in this process");
        assert!(!waits(&nowhere, Some(Instant::now())), "asked today");
    }
}
