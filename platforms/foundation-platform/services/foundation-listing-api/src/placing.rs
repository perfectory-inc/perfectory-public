//! A listing's places: each PNU it names (its `primary_pnu`, each asset's `pnu`) asked of the data API's
//! `GET /v1/places:lookup`, the one indexed lookup of the place registry, and written as its `place_id`.
//!
//! A write asks once, briefly ([`ON_WRITE`]): a place found is written at once, a PNU no place had is written with
//! the reason `no_place_id`, and an answer not had in time (the data API down, slow or not run) leaves the reason
//! `pending`. A PNU the version it replaces already placed keeps that place and reason, so an edit that moves
//! nothing changes no place (and sends no direct listing back to review). [`reask`] asks again, in the background,
//! every listing whose newest version waits: `pending` (or no reason, a version written before places were asked)
//! every round, `no_place_id` once a day (the registry grows), and appends what it learns as the contract's
//! `place` by `system`, the status unchanged. The resolution is the data API's: nothing here guesses a place.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context;
use reqwest::{redirect::Policy, StatusCode};
use serde_json::{json, Map, Value};
use sqlx::PgPool;
use uuid::Uuid;

use foundation_shared_kernel::pnu::is_pnu;

use crate::{
    held,
    write::{commit, method_of, Actor, Lifecycle, Write, Writes},
    Contract, Held,
};

/// How long a write waits for the data API: a lookup of one indexed row takes milliseconds in the Region, and a
/// member's save should not wait on a slow one; the background asks again.
pub const ON_WRITE: Duration = Duration::from_millis(300);
/// How long the background waits for one answer.
const IN_BACKGROUND: Duration = Duration::from_secs(5);
/// How often a PNU no place had is asked again.
const NO_PLACE_AGAIN: Duration = Duration::from_hours(24);
/// The most PNUs one write or one listing in the background asks: more wait (`pending`) for a later round.
const MAX_LOOKUPS: usize = 20;
/// The most listings one background round asks about, the longest unasked first.
const MAX_PER_ROUND: usize = 100;
/// A place not had yet: the data API did not answer in time.
const PENDING: &str = "pending";
/// No place ever had the PNU (as the data API's registry copy knows).
const NO_PLACE: &str = "no_place_id";

/// The data API's place lookup.
#[derive(Clone)]
pub struct Lookup {
    client: reqwest::Client,
    base: String,
}

/// What the data API answered for one PNU.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Place(String),
    NoPlace,
    NotNow,
}

impl Lookup {
    /// The lookup at `base` (the API edge, as the products read the data API).
    ///
    /// # Errors
    /// The HTTP client cannot be built.
    pub fn new(base: &str) -> anyhow::Result<Self> {
        Ok(Self {
            // The lookup answers 303 with the place in Location (an old code too: place_ids_sql's rule): read, not
            // followed.
            client: reqwest::Client::builder()
                .redirect(Policy::none())
                .build()
                .context("the data API client")?,
            base: base.trim_end_matches('/').to_owned(),
        })
    }

    async fn ask(&self, pnu: &str, within: Duration) -> Answer {
        let asked = self
            .client
            .get(format!("{}/v1/places:lookup", self.base))
            .query(&[("pnu", pnu)])
            .timeout(within)
            .send()
            .await;
        let response = match asked {
            Ok(response) => response,
            Err(error) => {
                tracing::info!(%error, "the data API did not answer a place lookup in time");
                return Answer::NotNow;
            }
        };
        match response.status() {
            StatusCode::SEE_OTHER => response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|location| location.to_str().ok())
                .and_then(|location| location.strip_prefix("/v1/places/"))
                .filter(|place| !place.is_empty() && !place.contains('/'))
                .map_or(Answer::NotNow, |place| Answer::Place(place.to_owned())),
            StatusCode::NOT_FOUND => Answer::NoPlace,
            status => {
                tracing::info!(%status, "the data API refused a place lookup");
                Answer::NotNow
            }
        }
    }
}

/// Writes each place of `document` (its `primary_pnu` and its assets' `pnu`): kept from `before` where the PNU is
/// the same and `before` placed it, else asked of `lookup` (each PNU once, at most [`MAX_LOOKUPS`], all of them within
/// `within`; none, or not in time: `pending`).
pub(crate) async fn place(
    lookup: Option<&Lookup>,
    within: Duration,
    document: &mut Map<String, Value>,
    before: Option<&Value>,
) {
    let earlier: Vec<&Value> = before
        .into_iter()
        .chain(
            before
                .and_then(|before| before["assets"].as_array())
                .into_iter()
                .flatten(),
        )
        .collect();
    // A PNU `before` placed keeps its place.
    let kept: BTreeMap<String, Value> = earlier
        .iter()
        .filter_map(|at| {
            let pnu = at.get("pnu").or_else(|| at.get("primary_pnu"))?.as_str()?;
            let place = at.get("place_id").filter(|place| !place.is_null())?;
            Some((pnu.to_owned(), place.clone()))
        })
        .collect();
    let named = std::iter::once(document.get("primary_pnu"))
        .chain(
            document
                .get("assets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|asset| asset.get("pnu")),
        )
        .filter_map(|pnu| pnu?.as_str())
        .filter(|pnu| is_pnu(pnu) && !kept.contains_key(*pnu))
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    let answers = ask_all(lookup, within, named.into_iter().take(MAX_LOOKUPS)).await;
    let of = |pnu: &Value| -> (Value, Value) {
        let Some(pnu) = pnu.as_str() else {
            return (Value::Null, Value::Null);
        };
        if let Some(place) = kept.get(pnu) {
            return (place.clone(), Value::Null);
        }
        match answers.get(pnu) {
            Some(Answer::Place(place)) => (json!(place), Value::Null),
            Some(Answer::NoPlace) => (Value::Null, json!(NO_PLACE)),
            Some(Answer::NotNow) | None => (Value::Null, json!(PENDING)),
        }
    };
    let (place, reason) = of(document.get("primary_pnu").unwrap_or(&Value::Null));
    document.insert("place_id".to_owned(), place);
    document.insert("place_unresolved_reason".to_owned(), reason);
    if let Some(Value::Array(assets)) = document.get_mut("assets") {
        for asset in assets.iter_mut().filter_map(Value::as_object_mut) {
            let (place, reason) = of(asset.get("pnu").unwrap_or(&Value::Null));
            asset.insert("place_id".to_owned(), place);
            asset.insert("place_unresolved_reason".to_owned(), reason);
        }
    }
}

/// Each of `pnus` asked of `lookup` at once, the answers had within `within`; a PNU not answered by then is left out.
async fn ask_all(
    lookup: Option<&Lookup>,
    within: Duration,
    pnus: impl Iterator<Item = String>,
) -> BTreeMap<String, Answer> {
    let Some(lookup) = lookup else {
        return BTreeMap::new();
    };
    let mut asking = tokio::task::JoinSet::new();
    for pnu in pnus {
        let lookup = lookup.clone();
        asking.spawn(async move {
            let answer = lookup.ask(&pnu, within).await;
            (pnu, answer)
        });
    }
    let mut answers = BTreeMap::new();
    // Dropping the set at the deadline aborts the asks still going.
    let _ = tokio::time::timeout(within, async {
        while let Some(Ok((pnu, answer))) = asking.join_next().await {
            answers.insert(pnu, answer);
        }
    })
    .await;
    answers
}

/// A write's places ([`place`] within [`ON_WRITE`]).
pub(crate) async fn on_write(
    writes: &Writes,
    document: &mut Map<String, Value>,
    before: Option<&Value>,
) {
    place(writes.lookup.as_ref(), ON_WRITE, document, before).await;
}

/// Runs [`reask`] at the start and every five minutes, in the background, while `writes` has a lookup.
pub fn ask_again_in_background(pool: PgPool, writes: Arc<Writes>) {
    let Some(lookup) = writes.lookup.clone() else {
        tracing::warn!("no data API: every new place waits (pending)");
        return;
    };
    tokio::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(300));
        let mut asked = BTreeMap::new();
        loop {
            every.tick().await;
            match reask(
                &pool,
                &writes.contract,
                &writes.lifecycle,
                &lookup,
                &mut asked,
            )
            .await
            {
                Ok(done) if done.asked > 0 => {
                    tracing::info!(
                        asked = done.asked,
                        new_versions = done.placed,
                        "listings asked for their places"
                    );
                }
                Ok(_) => {}
                Err(error) => tracing::error!(
                    error = format!("{error:#}"),
                    "the waiting places were not asked again"
                ),
            }
        }
    });
}

/// Whether `document` (or one of its assets) names a PNU it has no place for, and why: a reason to ask again now.
fn waits(document: &Value, asked: Option<Instant>) -> bool {
    let unplaced = |at: &Value, pnu: &str| {
        at[pnu].is_string()
            && at["place_id"].is_null()
            && match at["place_unresolved_reason"].as_str() {
                Some(NO_PLACE) => asked.is_none_or(|at| at.elapsed() >= NO_PLACE_AGAIN),
                _ => true,
            }
    };
    unplaced(document, "primary_pnu")
        || document["assets"]
            .as_array()
            .is_some_and(|assets| assets.iter().any(|asset| unplaced(asset, "pnu")))
}

/// When a listing last changed other than by being placed: a `place` version keeps this date (the site shows it as the
/// listing's edit; `recorded_at` holds when the version was written).
async fn changed_at(pool: &PgPool, listing_id: Uuid) -> anyhow::Result<Value> {
    Ok(sqlx::query_scalar(
        "SELECT to_jsonb(updated_at) FROM listing.listing_version WHERE listing_id = $1 \
         AND action IS DISTINCT FROM 'place' ORDER BY version DESC LIMIT 1",
    )
    .bind(listing_id)
    .fetch_one(pool)
    .await?)
}

/// What one round of [`reask`] did.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Placing {
    /// Listings asked about.
    pub asked: usize,
    /// Listings that got a new version: a place, or why there is none, learned.
    pub placed: usize,
}

/// Asks again for every listing whose newest version waits for a place, and appends a `place` version to each
/// whose places it learned. `asked` holds when each was last asked, across rounds.
///
/// # Errors
/// The store refuses a read or a write.
pub async fn reask(
    pool: &PgPool,
    contract: &Contract,
    lifecycle: &Lifecycle,
    lookup: &Lookup,
    asked: &mut BTreeMap<Uuid, Instant>,
) -> anyhow::Result<Placing> {
    let candidates: Vec<Uuid> = sqlx::query_scalar(
        "SELECT listing_id FROM listing.listing_current WHERE status <> 'closed' AND \
         ((primary_pnu IS NOT NULL AND place_id IS NULL) \
          OR attributes->'assets' @? '$[*] ? (exists(@.pnu) && @.pnu != null && (!exists(@.place_id) || @.place_id == null))') \
         ORDER BY listing_id",
    )
    .fetch_all(pool)
    .await?;
    // One-off (2026-12-22): the first rounds dated their versions as changes; each is dated back once, then this goes.
    let misdated: BTreeSet<Uuid> = sqlx::query_scalar(
        "SELECT c.listing_id FROM listing.listing_current AS c WHERE c.status <> 'closed' AND c.updated_at <> \
         (SELECT v.updated_at FROM listing.listing_version AS v WHERE v.listing_id = c.listing_id \
          AND v.action IS DISTINCT FROM 'place' ORDER BY v.version DESC LIMIT 1)",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect();
    let mut done = Placing::default();
    // The longest unasked first, so a round's cap never starves the rest.
    let mut candidates: Vec<Uuid> = misdated
        .iter()
        .copied()
        .chain(candidates)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    candidates.sort_by_key(|listing_id| asked.get(listing_id).copied());
    for listing_id in candidates {
        if done.asked >= MAX_PER_ROUND {
            break;
        }
        let Some(Held {
            document,
            owner,
            brokerage,
            business,
            contract: recorded,
        }) = held(pool, listing_id).await?
        else {
            continue;
        };
        if !misdated.contains(&listing_id) && !waits(&document, asked.get(&listing_id).copied()) {
            continue;
        }
        asked.insert(listing_id, Instant::now());
        done.asked += 1;
        let Value::Object(mut next) = document.clone() else {
            continue;
        };
        // Nothing is kept: every unplaced PNU is asked again, a placed one keeps its place.
        place(Some(lookup), IN_BACKGROUND, &mut next, Some(&document)).await;
        next.insert("updated_at".to_owned(), changed_at(pool, listing_id).await?);
        let unchanged = ["place_id", "place_unresolved_reason", "updated_at"]
            .iter()
            .all(|field| next.get(*field) == document.get(*field))
            && next.get("assets") == document.get("assets");
        if unchanged {
            continue;
        }
        let from = document["status"].as_str().unwrap_or_default().to_owned();
        let transition = lifecycle
            .find("place", Some(&from), method_of(brokerage))
            .with_context(|| format!("the contract has no place of a {from} listing"))?;
        let version = document["version"].as_i64().unwrap_or_default();
        next.insert("version".to_owned(), json!(version + 1));
        next.insert("status".to_owned(), json!(transition.to));
        let write = Write {
            action: "place",
            actor: Actor::System,
            member: None,
            part: "system",
            document: next.into(),
            owner,
            brokerage,
            business,
            before: Some(json!({ "version": version, "place_id": document["place_id"] })),
            reason: None,
            recorded: Some(&recorded),
        };
        // Another write meanwhile placed it again or moved it: the next round sees that version.
        if commit(pool, contract, &write).await? {
            done.placed += 1;
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::waits;

    #[test]
    fn a_listing_waits_while_a_pnu_it_names_has_no_place_and_no_place_is_asked_daily() {
        let placed =
            json!({"primary_pnu": "1", "place_id": "p", "assets": [{"pnu": "1", "place_id": "p"}]});
        assert!(!waits(&placed, None));
        let legacy = json!({"primary_pnu": "1", "place_id": null, "assets": []});
        assert!(
            waits(&legacy, Some(std::time::Instant::now())),
            "no reason: written before places were asked"
        );
        let asset = json!({"primary_pnu": "1", "place_id": "p", "assets": [{"pnu": "2", "place_unresolved_reason": "pending"}]});
        assert!(waits(&asset, Some(std::time::Instant::now())));
        let none =
            json!({"primary_pnu": "1", "place_id": null, "place_unresolved_reason": "no_place_id"});
        assert!(waits(&none, None), "never asked in this process");
        assert!(
            !waits(&none, Some(std::time::Instant::now())),
            "asked today"
        );
        assert!(
            !waits(&json!({"primary_pnu": null, "place_id": null}), None),
            "no PNU, nothing to ask"
        );
    }
}
