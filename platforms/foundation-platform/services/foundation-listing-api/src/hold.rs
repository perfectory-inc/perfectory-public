//! The daily standing run's step for the listing store: a stopped office's or business's listings pause, a closed one's
//! close.
//!
//! An office or business that stopped (suspended, or with no member left) shows no listing, and one open again shows its
//! listings again (12-02 notifications brief 11.4, 11.8). One closed for good does not come back: its listings close, so
//! the days its papers are kept for start.
//!
//! `listers` names every office and business with a listing not closed; the member service says which of them
//! stopped or closed (`foundation-member-api lister-standing`, the one rule of an open office or business); `hold` then
//! appends to each published listing of a stopped one a paused copy (the contract's `pause`, by `system`), to each
//! paused listing of an open one a published copy (`resume`) and to each listing of a closed one a closed copy
//! (`wind_up`), each with its outbox event and one audit event of source `standing`, in one transaction. A second run
//! changes nothing.

use std::collections::BTreeSet;

use anyhow::{bail, Context};
use foundation_shared_kernel::settings::non_blank;
use serde::Serialize;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    audit::Actor,
    held,
    write::{commit, method_of, Lifecycle, Write},
    Contract, Held,
};

/// `listers`' and `hold`'s settings.
#[derive(Debug, clap::Args)]
pub struct HoldSettings {
    /// The `foundation` database as the listing hold role (`foundation_listing_holder`), its password from
    /// `PGPASSWORD` when the URL has none.
    #[arg(long = "database-url", env = foundation_shared_kernel::settings::names::LISTING_HOLD_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// Offices and businesses the member service holds stopped: their published listings pause.
    #[arg(long, num_args = 0..)]
    pub stopped: Vec<Uuid>,
    /// Offices and businesses the member service holds closed for good: their listings close.
    #[arg(long, num_args = 0..)]
    pub closed: Vec<Uuid>,
    /// Offices and businesses the member service holds open: their paused listings are published again.
    #[arg(long, num_args = 0..)]
    pub open: Vec<Uuid>,
}

/// The offices and businesses with a listing not closed, as `listers` prints them.
#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct Listers {
    /// Offices, sorted.
    pub brokerages: Vec<Uuid>,
    /// Businesses, sorted.
    pub businesses: Vec<Uuid>,
}

/// The offices and businesses whose listings `hold` may change.
///
/// # Errors
/// The store refuses the read.
pub async fn listers(pool: &PgPool) -> anyhow::Result<Listers> {
    let (brokerages, businesses): (Vec<Option<Uuid>>, Vec<Option<Uuid>>) =
        sqlx::query_as::<_, (Option<Uuid>, Option<Uuid>)>(
            "SELECT DISTINCT brokerage_id, business_id FROM listing.listing_current \
             WHERE status <> 'closed'",
        )
        .fetch_all(pool)
        .await?
        .into_iter()
        .unzip();
    let sorted = |ids: Vec<Option<Uuid>>| {
        ids.into_iter()
            .flatten()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    Ok(Listers {
        brokerages: sorted(brokerages),
        businesses: sorted(businesses),
    })
}

/// What a `hold` run did: the run prints it as one JSON line.
#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct Holding {
    /// The listings it paused.
    pub paused: usize,
    /// The listings it published again.
    pub resumed: usize,
    /// The listings it closed.
    pub closed: usize,
}

/// Pauses the published listings of `stopped`, closes every listing of `closed` and publishes again the paused listings
/// of `open`.
///
/// # Errors
/// An id is in two of the three, the store refuses a read or a write, or another write changed a listing meanwhile
/// (a second run finishes it).
pub async fn hold(
    pool: &PgPool,
    contract: &Contract,
    lifecycle: &Lifecycle,
    stopped: &[Uuid],
    closed: &[Uuid],
    open: &[Uuid],
) -> anyhow::Result<Holding> {
    let named = [stopped, closed, open].concat();
    if named.iter().collect::<BTreeSet<_>>().len() != named.len() {
        bail!("an office or business is named twice: stopped, closed or open");
    }
    let mut done = Holding::default();
    for (action, from, of) in [
        ("pause", "published", stopped),
        ("wind_up", "draft", closed),
        ("wind_up", "in_review", closed),
        ("wind_up", "rejected", closed),
        ("wind_up", "published", closed),
        ("wind_up", "paused", closed),
        ("resume", "paused", open),
    ] {
        let listings: Vec<Uuid> = sqlx::query_scalar(
            "SELECT listing_id FROM listing.listing_current WHERE status = $1 \
             AND (brokerage_id = ANY($2) OR business_id = ANY($2)) ORDER BY listing_id",
        )
        .bind(from)
        .bind(of)
        .fetch_all(pool)
        .await?;
        for listing_id in listings {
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
            let transition = lifecycle
                .find(action, Some(from), method_of(brokerage))
                .with_context(|| format!("the contract has no {action} of a {from} listing"))?;
            let version = document["version"].as_i64().unwrap_or_default();
            let serde_json::Value::Object(mut next) = document else {
                bail!("listing {listing_id} is not an object");
            };
            next.insert("version".to_owned(), json!(version + 1));
            next.insert("status".to_owned(), json!(transition.to));
            next.insert("updated_at".to_owned(), json!(chrono::Utc::now()));
            let write = Write {
                action,
                actor: Actor::Standing,
                member: None,
                part: "system",
                document: next.into(),
                owner,
                brokerage,
                business,
                before: Some(json!({ "version": version, "status": from })),
                reason: None,
                recorded: Some(&recorded),
            };
            if !commit(pool, contract, &write).await? {
                bail!("listing {listing_id} changed while it was held; run again");
            }
            match action {
                "pause" => done.paused += 1,
                "wind_up" => done.closed += 1,
                _ => done.resumed += 1,
            }
        }
    }
    Ok(done)
}

/// Runs `listers` (`list` true) or `hold`: one JSON line.
///
/// # Errors
/// The store does not connect, or the read or [`hold`] fails.
pub async fn run(settings: &HoldSettings, list: bool) -> anyhow::Result<serde_json::Value> {
    let pool = PgPool::connect(&settings.database_url)
        .await
        .context("the listing store does not connect")?;
    if list {
        return Ok(serde_json::to_value(listers(&pool).await?)?);
    }
    let held = hold(
        &pool,
        &Contract::load()?,
        &Lifecycle::from_contract(&crate::schema()?)?,
        &settings.stopped,
        &settings.closed,
        &settings.open,
    )
    .await?;
    Ok(serde_json::to_value(held)?)
}
