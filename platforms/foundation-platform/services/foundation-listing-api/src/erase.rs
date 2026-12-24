//! Closing the listings of members who left (config/privacy-retention.contract.json): the daily erasure run's step
//! for the listing store.
//!
//! Each listing a leaving member owns gets one more version, the newest's copy (its fields, places and contract), with
//! its outbox event and one audit event of source `erasure`, in one transaction: an office's listing is the office's
//! (12-02 notifications brief 12.1), so it is handed over, its status kept and its owner emptied (the contract's
//! `hand_over`), and its office's members hold it; any other whose newest version is not closed is closed (`erase`).
//! Both by `system`. A handed-over listing names the member no more and a closed one is left as it is, so a second run
//! changes nothing.
//!
//! Then, whoever left, every listing whose newest version was closed longer ago than the store's kept kind's days
//! (`listing_advertisement`) leaves whole through `listing.listings_past_retention`: its versions and their outbox
//! events (the lakehouse copy follows them). Before it, the erasure run asks `erase-owner --photos` for the photo keys
//! only those listings name (`listing.photos_past_retention`, which changes nothing) and deletes them from the photo
//! store and its copy, so a run that fails between leaves the listings for the next run.
//!
//! Last, every report decided longer ago than the reports' kept kind's days (`dispute_record`) leaves with its
//! decision and its events through `listing.listing_reports_past_retention`, and so does every report still waiting
//! that was filed as long ago.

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
    write::{commit, Lifecycle, Write},
    Contract, Held,
};

/// `erase-owner`'s settings.
#[derive(Debug, clap::Args)]
pub struct EraseSettings {
    /// The `foundation` database as the listing eraser role (`foundation_listing_eraser`), its password from
    /// `PGPASSWORD` when the URL has none.
    #[arg(long = "database-url", env = foundation_shared_kernel::settings::names::LISTING_ERASE_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// `<kind>=<days>` for each kind of `config/privacy-retention.contract.json` this store keeps, which the erasure
    /// run passes: [`EXPIRES`] and [`REPORTS_EXPIRE`], each at most once and nothing else.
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
/// The kind this store keeps a report as, from its decision or, undecided, from its filing.
pub const REPORTS_EXPIRE: &str = "dispute_record";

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

/// `kind`'s days from `keep`, refused unless `keep` names only this store's kinds, each at most once, and `kind`.
fn expiry_days(keep: &[(String, u16)], kind: &str) -> anyhow::Result<u16> {
    let mut seen = BTreeSet::new();
    for (named, _) in keep {
        if ![EXPIRES, REPORTS_EXPIRE].contains(&named.as_str()) || !seen.insert(named) {
            bail!(
                "--keep names {keep:?}; this store ends {EXPIRES} and {REPORTS_EXPIRE}, each once"
            );
        }
    }
    keep.iter()
        .find(|(named, _)| named == kind)
        .map(|(_, days)| *days)
        .with_context(|| format!("--keep names no {kind}"))
}

/// What a run did: the run prints it as one JSON line.
#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct Erased {
    /// The members asked for.
    pub owners: usize,
    /// The listings it closed.
    pub listings_closed: usize,
    /// The offices' listings it handed over to their office.
    pub listings_handed_over: usize,
    /// Their listings that were closed already.
    pub already_closed: usize,
    /// The listings, anyone's, that left whole: closed longer ago than their period.
    pub listings_expired: usize,
    /// The reports that left: decided, or filed and never decided, longer ago than their period.
    pub reports_expired: usize,
}

/// Hands the members' office listings over and closes the rest, then ends what is past its period.
///
/// Hands every office's listing `members` own over to its office and closes every other, then deletes every listing closed longer ago than [`EXPIRES`]' days in `keep`
/// and every report decided, or filed and never decided, longer ago than [`REPORTS_EXPIRE`]' days, and the members' photo upload counts.
///
/// # Errors
/// `keep` does not name both kinds once and nothing else, the store refuses a read or a write, a listing's status has no `erase` in the
/// contract, or another write changed a listing while it was closed (a second run finishes it).
pub async fn erase_owners(
    pool: &PgPool,
    contract: &Contract,
    lifecycle: &Lifecycle,
    members: &[Uuid],
    keep: &[(String, u16)],
) -> anyhow::Result<Erased> {
    let days = expiry_days(keep, EXPIRES)?;
    let report_days = expiry_days(keep, REPORTS_EXPIRE)?;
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
            business,
            contract: recorded,
        }) = held(pool, listing_id).await?
        else {
            continue;
        };
        let from = document["status"].as_str().unwrap_or_default().to_owned();
        let method = crate::write::method_of(brokerage);
        let action = if brokerage.is_some() {
            "hand_over"
        } else if from == "closed" {
            erased.already_closed += 1;
            continue;
        } else {
            "erase"
        };
        let transition = lifecycle
            .find(action, Some(&from), method)
            .with_context(|| format!("the contract has no {action} of a {from} listing"))?;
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
            member: None,
            part: "system",
            document: closed.into(),
            owner,
            brokerage,
            business,
            before: Some(json!({ "version": version, "status": from })),
            reason: None,
            owners: None,
            recorded: Some(&recorded),
        };
        if !commit(pool, contract, &write).await? {
            bail!("listing {listing_id} changed while the erasure wrote it; run again");
        }
        if brokerage.is_some() {
            erased.listings_handed_over += 1;
        } else {
            erased.listings_closed += 1;
        }
    }
    sqlx::query("SELECT listing.photo_uploads_ended($1)")
        .bind(&members)
        .execute(pool)
        .await
        .context("ending the count of photo uploads")?;
    let expired: Vec<Uuid> = sqlx::query_scalar("SELECT listing.listings_past_retention($1)")
        .bind(i32::from(days))
        .fetch_all(pool)
        .await
        .context("ending the listings past their period")?;
    erased.listings_expired = expired.len();
    let reports: i32 = sqlx::query_scalar("SELECT listing.listing_reports_past_retention($1)")
        .bind(i32::from(report_days))
        .fetch_one(pool)
        .await
        .context("ending the reports past their period")?;
    erased.reports_expired = usize::try_from(reports).unwrap_or_default();
    Ok(erased)
}

/// The photo keys only the listings past [`EXPIRES`]' days in `keep` name, sorted; changes nothing.
///
/// # Errors
/// `keep` names another kind or one twice, or no [`EXPIRES`], or the store refuses the read.
pub async fn photos_past_retention(
    pool: &PgPool,
    keep: &[(String, u16)],
) -> anyhow::Result<Vec<String>> {
    let days = expiry_days(keep, EXPIRES)?;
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
        let both = keep(&[(EXPIRES, 183), (REPORTS_EXPIRE, 1095)]);
        assert_eq!(expiry_days(&both, EXPIRES).ok(), Some(183));
        assert_eq!(expiry_days(&both, REPORTS_EXPIRE).ok(), Some(1095));
        assert_eq!(
            expiry_days(&keep(&[(EXPIRES, 183)]), EXPIRES).ok(),
            Some(183),
            "the photos read needs only the listings' kind"
        );
        assert!(expiry_days(&[], EXPIRES).is_err(), "missing");
        assert!(
            expiry_days(&keep(&[(EXPIRES, 1), (EXPIRES, 2)]), EXPIRES).is_err(),
            "twice"
        );
        assert!(
            expiry_days(&keep(&[(EXPIRES, 1), ("other", 2)]), EXPIRES).is_err(),
            "another kind"
        );
        assert!(kept("listing_advertisement=0").is_err());
        assert_eq!(
            kept("listing_advertisement=183"),
            Ok((EXPIRES.to_owned(), 183))
        );
    }
}
