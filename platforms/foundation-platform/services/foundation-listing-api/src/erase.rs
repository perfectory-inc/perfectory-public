//! Closing the listings of members who left (config/privacy-retention.contract.json): the daily erasure run's step
//! for the listing store.
//!
//! Each listing a leaving member owns whose newest version is not closed gets one more version, the newest's copy
//! (its fields, places and contract) closed (the contract's `erase` transition, by `system`), with its outbox event and one audit event of source
//! `erasure`, in one transaction. A closed listing is left as it is, so a second run changes nothing.
//!
//! Then, whoever left, every listing whose newest version was closed longer ago than the store's kept kind's days
//! (`listing_advertisement`) leaves whole through `listing.listings_past_retention`: its versions and their outbox
//! events (the lakehouse copy follows them). Before it, the erasure run asks `erase-owner --photos` for the photo keys
//! only those listings name (`listing.photos_past_retention`, which changes nothing) and deletes them from the photo
//! store and its copy, so a run that fails between leaves the listings for the next run.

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
    /// `<kind>=<days>` for the kind of `config/privacy-retention.contract.json` this store keeps after a closing,
    /// which the erasure run passes: exactly [`EXPIRES`], once.
    #[arg(long = "keep", value_parser = kept)]
    pub keep: Vec<(String, u16)>,
    /// Print only the photo keys the listings past their period alone name, as one JSON list, and change nothing.
    #[arg(long, conflicts_with = "members")]
    pub photos: bool,
    /// Print only the photo keys a version the public sees names (the photos whose markers stay), as one JSON list,
    /// and change nothing: the erasure run deletes every other marker after it closes and deletes listings.
    #[arg(long, conflicts_with_all = ["members", "photos"])]
    pub shown_photos: bool,
    /// The members who left; none on a day with no leaving, when the run only ends the listings past their period.
    pub members: Vec<Uuid>,
}

/// The kind this store keeps after a listing closes, by its retention contract name.
pub const EXPIRES: &str = "listing_advertisement";

/// One `<kind>=<days>`.
fn kept(raw: &str) -> Result<(String, u16), String> {
    let (kind, days) = raw
        .split_once('=')
        .ok_or_else(|| format!("{raw:?} is not <kind>=<days>"))?;
    let days: u16 = days
        .parse()
        .map_err(|_| format!("{days:?} is not a number of days"))?;
    if days == 0 {
        return Err(format!(
            "{raw:?} keeps nothing; a retention is at least a day"
        ));
    }
    Ok((kind.to_owned(), days))
}

/// [`EXPIRES`]' days from `keep`, refused unless `keep` names it once and nothing else.
fn expiry_days(keep: &[(String, u16)]) -> anyhow::Result<u16> {
    match keep {
        [(kind, days)] if kind == EXPIRES => Ok(*days),
        _ => bail!("--keep names {keep:?}; this store ends exactly {EXPIRES}, once"),
    }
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
    /// The listings, anyone's, that left whole: closed longer ago than their period.
    pub listings_expired: usize,
}

/// Closes every listing `members` own, then deletes every listing closed longer ago than [`EXPIRES`]' days in `keep`.
///
/// # Errors
/// `keep` is not exactly [`EXPIRES`], the store refuses a read or a write, a listing's status has no `erase` in the
/// contract, or another write changed a listing while it was closed (a second run finishes it).
pub async fn erase_owners(
    pool: &PgPool,
    contract: &Contract,
    lifecycle: &Lifecycle,
    members: &[Uuid],
    keep: &[(String, u16)],
) -> anyhow::Result<Erased> {
    let days = expiry_days(keep)?;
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
    let expired: Vec<Uuid> = sqlx::query_scalar("SELECT listing.listings_past_retention($1)")
        .bind(i32::from(days))
        .fetch_all(pool)
        .await
        .context("ending the listings past their period")?;
    erased.listings_expired = expired.len();
    Ok(erased)
}

/// The photo keys only the listings past [`EXPIRES`]' days in `keep` name, sorted; changes nothing.
///
/// # Errors
/// `keep` is not exactly [`EXPIRES`], or the store refuses the read.
pub async fn photos_past_retention(
    pool: &PgPool,
    keep: &[(String, u16)],
) -> anyhow::Result<Vec<String>> {
    let days = expiry_days(keep)?;
    sqlx::query_scalar("SELECT listing.photos_past_retention($1)")
        .bind(i32::from(days))
        .fetch_one(pool)
        .await
        .context("reading the photos of the listings past their period")
}

/// Runs `erase-owner`: connects as the eraser and closes the members' listings and deletes the listings past their
/// period; with `--photos`, reads only their photo keys.
///
/// # Errors
/// The store does not connect, or [`erase_owners`] fails.
pub async fn run(settings: &EraseSettings) -> anyhow::Result<serde_json::Value> {
    let pool = PgPool::connect(&settings.database_url)
        .await
        .context("the listing store does not connect")?;
    if settings.photos {
        return Ok(json!(photos_past_retention(&pool, &settings.keep).await?));
    }
    if settings.shown_photos {
        return Ok(json!(crate::photo::shown_photos(&pool, None).await?));
    }
    let erased = erase_owners(
        &pool,
        &Contract::load()?,
        &Lifecycle::from_contract(&crate::schema()?)?,
        &settings.members,
        &settings.keep,
    )
    .await?;
    Ok(serde_json::to_value(erased)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kept_kind_is_exactly_the_stores_expiry() {
        let keep = |pairs: &[(&str, u16)]| -> Vec<(String, u16)> {
            pairs
                .iter()
                .map(|(kind, days)| ((*kind).to_owned(), *days))
                .collect()
        };
        assert_eq!(expiry_days(&keep(&[(EXPIRES, 183)])).ok(), Some(183));
        assert!(expiry_days(&[]).is_err(), "missing");
        assert!(
            expiry_days(&keep(&[(EXPIRES, 1), (EXPIRES, 2)])).is_err(),
            "twice"
        );
        assert!(expiry_days(&keep(&[("other", 2)])).is_err(), "another kind");
        assert!(kept("listing_advertisement=0").is_err());
        assert_eq!(
            kept("listing_advertisement=183"),
            Ok((EXPIRES.to_owned(), 183))
        );
    }
}
