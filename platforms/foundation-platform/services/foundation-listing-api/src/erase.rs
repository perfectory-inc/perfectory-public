//! Closing the listings of members who left (config/privacy-retention.contract.json): the daily erasure run's step
//! for the listing store.
//!
//! Each listing a leaving member owns whose newest version is not closed gets one more version, the newest's copy
//! (its fields, places and contract) closed (the contract's `erase` transition, by `system`), with its outbox event and one audit event of source
//! `erasure`, in one transaction. A closed listing is left as it is, so a second run changes nothing.

use std::collections::BTreeSet;

use anyhow::{bail, Context};
use foundation_shared_kernel::settings::non_blank;
use serde::Serialize;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    held,
    write::{commit, Actor, Lifecycle, Write},
    Contract, Held,
};

/// `erase-owner`'s settings.
#[derive(Debug, clap::Args)]
pub struct EraseSettings {
    /// The `foundation` database as the listing eraser role (`foundation_listing_eraser`), its password from
    /// `PGPASSWORD` when the URL has none.
    #[arg(long = "database-url", env = foundation_shared_kernel::settings::names::LISTING_ERASE_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// The members who left.
    #[arg(required = true)]
    pub members: Vec<Uuid>,
}

/// What a run did: the run prints it as one JSON line.
#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct Erased {
    /// The members asked for.
    pub owners: usize,
    /// The listings it closed.
    pub listings_closed: usize,
    /// Their listings that were closed already.
    pub already_closed: usize,
}

/// Closes every listing `members` own.
///
/// # Errors
/// The store refuses a read or a write, a listing's status has no `erase` in the contract, or another write changed a
/// listing while it was closed (a second run finishes it).
pub async fn erase_owners(
    pool: &PgPool,
    contract: &Contract,
    lifecycle: &Lifecycle,
    members: &[Uuid],
) -> anyhow::Result<Erased> {
    let members: Vec<Uuid> = members
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut erased = Erased {
        owners: members.len(),
        ..Erased::default()
    };
    let listings: Vec<Uuid> = sqlx::query_scalar(
        "SELECT listing_id FROM listing.listing_current WHERE owner_member_id = ANY($1) ORDER BY listing_id",
    )
    .bind(&members)
    .fetch_all(pool)
    .await?;
    for listing_id in listings {
        let Some(Held {
            document,
            owner,
            brokerage,
            contract: recorded,
        }) = held(pool, listing_id).await?
        else {
            continue;
        };
        let from = document["status"].as_str().unwrap_or_default().to_owned();
        if from == "closed" {
            erased.already_closed += 1;
            continue;
        }
        let transition = lifecycle
            .find("erase", Some(&from))
            .with_context(|| format!("the contract has no erase of a {from} listing"))?;
        let version = document["version"].as_i64().unwrap_or_default();
        let serde_json::Value::Object(mut closed) = document else {
            bail!("listing {listing_id} is not an object");
        };
        closed.insert("version".to_owned(), json!(version + 1));
        closed.insert("status".to_owned(), json!(transition.to));
        closed.insert("updated_at".to_owned(), json!(chrono::Utc::now()));
        let write = Write {
            action: &transition.action,
            actor: Actor::Erasure,
            document: closed.into(),
            owner,
            brokerage,
            before: Some(json!({ "version": version, "status": from })),
            reason: None,
            recorded: Some(&recorded),
        };
        if !commit(pool, contract, &write).await? {
            bail!("listing {listing_id} changed while it was closed; run again");
        }
        erased.listings_closed += 1;
    }
    Ok(erased)
}

/// Runs `erase-owner`: connects as the eraser and closes the members' listings.
///
/// # Errors
/// The store does not connect, or [`erase_owners`] fails.
pub async fn run(settings: &EraseSettings) -> anyhow::Result<Erased> {
    let pool = PgPool::connect(&settings.database_url)
        .await
        .context("the listing store does not connect")?;
    erase_owners(
        &pool,
        &Contract::load()?,
        &Lifecycle::from_contract(&crate::schema()?)?,
        &settings.members,
    )
    .await
}
