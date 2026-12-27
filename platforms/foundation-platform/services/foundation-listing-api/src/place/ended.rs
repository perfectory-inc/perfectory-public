//! Which listings' land has ended: a parcel they name was divided, merged or closed, and no place has taken it over.
//!
//! The place the listing is written with is asked, never its number: a number used again is another land's. Nothing is
//! taken down and nothing moves by itself; the listing says it (`land_ended`) until its lister names the land again.

use std::collections::{BTreeMap, BTreeSet};

use futures_util::{stream, StreamExt as _};
use serde_json::Value;
use sqlx::{types::Json, PgPool};
use uuid::Uuid;

use super::{values::NOT_OVER, Places, PENDING};
use crate::fields::{lines, Fields};

/// The places asked at once.
const AT_ONCE: usize = 4;
/// What the registry says of a place that ended.
const ENDED: &str = "historic";
/// The most listings, of a hundred, whose land may end from one day to the next: more is a registry gone wrong.
const MOST_OF_A_HUNDRED: usize = 5;
/// As many may always end: of a few listings, one is many of a hundred.
const ALWAYS: usize = 5;

/// A listing not over.
#[derive(sqlx::FromRow)]
struct Standing {
    listing_id: Uuid,
    version: i32,
    said: Option<Vec<String>>,
    body: Json<Fields>,
}

/// Asks of every listing that is not over whether its land still stands, and writes it on those of which it changed.
///
/// Answers whether every place answered; a listing with one that did not is told of it another time.
/// None is written when too many would have ended at once.
///
/// # Errors
/// The store refuses a read or a write.
pub async fn mark(places: &Places, pool: &PgPool) -> anyhow::Result<bool> {
    let listings: Vec<Standing> = sqlx::query_as(&format!(
        "SELECT listing_id, version, ended_pnus AS said, jsonb_build_object('parcels', body->'parcels') AS body \
         FROM listing.listing WHERE {NOT_OVER} AND body->'parcels' @? '$[*] ? (exists(@.place_id))'"
    ))
    .fetch_all(pool)
    .await?;
    let text =
        |parcel: &Fields, name: &str| parcel.get(name).and_then(Value::as_str).map(str::to_owned);
    let asked: BTreeSet<String> = listings
        .iter()
        .flat_map(|listing| lines(&listing.body, "parcels"))
        .filter_map(|parcel| text(parcel, "place_id"))
        .collect();
    let answers: BTreeMap<String, String> = stream::iter(asked)
        .map(|place| async move {
            let standing = places.standing_of(&place).await;
            (place, standing)
        })
        .buffer_unordered(AT_ONCE)
        .collect()
        .await;
    let is = |parcel: &Fields, standing: &str| {
        text(parcel, "place_id")
            .and_then(|place| answers.get(&place))
            .is_some_and(|said| said == standing)
    };
    let mut changed = Vec::new();
    for listing in &listings {
        if lines(&listing.body, "parcels").any(|parcel| is(parcel, PENDING)) {
            continue;
        }
        let ended: Vec<String> = lines(&listing.body, "parcels")
            .filter(|parcel| is(parcel, ENDED))
            .filter_map(|parcel| text(parcel, "pnu"))
            .collect();
        let ended = (!ended.is_empty()).then_some(ended);
        if ended != listing.said {
            changed.push((listing, ended));
        }
    }
    let newly = changed
        .iter()
        .filter(|(listing, ended)| ended.is_some() && listing.said.is_none())
        .count();
    if newly > ALWAYS.max(listings.len() * MOST_OF_A_HUNDRED / 100) {
        tracing::error!(
            newly,
            of = listings.len(),
            "too many listings' land ended at once, and none was marked: see whether the place registry is right"
        );
        return Ok(true);
    }
    for (listing, ended) in &changed {
        // Moved meanwhile: the next time asks of where it is then.
        sqlx::query(
            "UPDATE listing.listing SET ended_pnus = $3::text[], \
                 land_ended_at = CASE WHEN $3::text[] IS NOT NULL THEN coalesce(land_ended_at, now()) END \
             WHERE listing_id = $1 AND version = $2",
        )
        .bind(listing.listing_id)
        .bind(listing.version)
        .bind(ended)
        .execute(pool)
        .await?;
    }
    if !changed.is_empty() {
        tracing::info!(
            newly,
            changed = changed.len(),
            "listings were marked by whether their land stands"
        );
    }
    Ok(!answers.values().any(|standing| standing == PENDING))
}
