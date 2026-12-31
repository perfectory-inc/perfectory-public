//! Letting go the listings of erased members (config/privacy-retention.contract.json): the daily erasure run's step
//! for the listing store.
//!
//! An organization's listing is the organization's, so an erased member's is handed over: one more version, the newest's
//! copy with no owner. Those in it hold it, and with no one in it no one sees it, until `wind_up` ends it. An old one of
//! no organization ends (`erase`). Both are written by `system` with one audit event of source `erasure`, in one
//! transaction. A handed-over listing names the member no more and an ended one is left as it is, so a second run changes
//! nothing. One who left and may still come back is not asked for: until then what is theirs is only not seen.
//!
//! Then, whoever left, every listing closed, or left half-written by its lister, longer ago than the store's kept kind's
//! days (`listing_advertisement`) leaves whole through `listing.listings_past_retention`, its versions with it, and so do the
//! erased members' photo uploads and anyone's older than a listing is written for ([`unnamed_days`]), through
//! `listing.photo_uploads_let_go`. Each writes the photos it named to `listing.photo_leaving` as it goes. The erasure run
//! then asks `erase-owner --photos` for those of them that no row names any more, deletes their files from the photo
//! store and its copy, and says so with `erase-owner --photos-left`; one that fails between leaves them for the next.
//!
//! Last, every report decided longer ago than the reports' kept kind's days (`dispute_record`) leaves with its
//! decision through `listing.listing_reports_past_retention`, and so does every report still waiting
//! that was filed as long ago.

use std::collections::BTreeSet;

use anyhow::{bail, Context};
use chrono::Utc;
use foundation_shared_kernel::settings::non_blank;
use serde::Serialize;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    audit::Actor,
    fields::Contract,
    listing::{
        state::Step,
        store::{commit_in, load_to_write, Listing, Write},
        write::ended_by_program,
    },
    photo::unnamed_days,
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
    /// Print only the photo keys whose files are to be deleted, those that left with the last row that named them, as one
    /// JSON list, and change nothing.
    #[arg(long, conflicts_with = "members")]
    pub photos: bool,
    /// Forget the photo keys of the JSON list on standard input, whose files are deleted, and print how many they were.
    #[arg(long, conflicts_with_all = ["members", "photos"])]
    pub photos_left: bool,
    /// Print only the photo keys a version the public sees names (the photos whose markers stay), as one JSON list,
    /// and change nothing: the erasure run deletes every other marker after it closes and deletes listings.
    #[arg(long, conflicts_with_all = ["members", "photos", "photos_left"])]
    pub shown_photos: bool,
    /// The members erased; none on a day with no erasing, when the run only ends the listings past their period.
    pub members: Vec<Uuid>,
}

/// The kind this store keeps a listing as once it closed or was left half-written, by its retention contract name.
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
    /// The listings it handed over to their organization.
    pub listings_handed_over: usize,
    /// Their listings that were closed already.
    pub already_closed: usize,
    /// The listings, anyone's, that left whole: closed, or left half-written, longer ago than their period.
    pub listings_expired: usize,
    /// The reports that left: decided, or filed and never decided, longer ago than their period.
    pub reports_expired: usize,
}

/// Hands the listing `listing_id` over to its organization: no member owns it any more. `false` when no one did.
async fn handed_over(pool: &PgPool, contract: &Contract, listing_id: Uuid) -> anyhow::Result<bool> {
    let mut tx = pool.begin().await?;
    let Some(listing) = load_to_write(&mut tx, listing_id)
        .await?
        .filter(|listing| listing.owner.is_some())
    else {
        return Ok(false);
    };
    let as_it_was = (listing.state.publication, listing.state.revision);
    let next = Listing {
        owner: None,
        updated_at: Utc::now(),
        ..listing.next(as_it_was, listing.body.clone())
    };
    let write = Write {
        action: "hand_over",
        actor: Some(Actor::Erasure),
        member: None,
        written_as: "system",
        reason: None,
        beside: None,
    };
    commit_in(&mut tx, contract, Some(&listing), &next, None, &write).await?;
    tx.commit().await?;
    Ok(true)
}

/// Hands the members' listings over to their organizations and ends those of none, then ends what is past its period.
///
/// Past it is every listing closed, or left half-written, longer ago than [`EXPIRES`]' days in `keep`, every report
/// decided, or filed and never decided, longer ago than [`REPORTS_EXPIRE`]' days, the members' photo uploads, and
/// anyone's asked for [`unnamed_days`] ago.
///
/// # Errors
/// `keep` does not name both kinds once and nothing else, or the store refuses a read or a write (a second run finishes
/// what is left).
pub async fn erase_owners(
    pool: &PgPool,
    contract: &Contract,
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
    let listings: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT listing_id, organization_id IS NOT NULL FROM listing.listing WHERE owner_member_id = ANY($1) \
         ORDER BY listing_id",
    )
    .bind(&members)
    .fetch_all(pool)
    .await?;
    for (listing_id, an_organizations) in listings {
        if an_organizations {
            if handed_over(pool, contract, listing_id).await? {
                erased.listings_handed_over += 1;
            }
        } else if ended_by_program(
            pool,
            contract,
            listing_id,
            (Step::Erase, "erase"),
            Actor::Erasure,
        )
        .await?
        {
            erased.listings_closed += 1;
        } else {
            erased.already_closed += 1;
        }
    }
    sqlx::query("SELECT listing.photo_uploads_let_go($1, $2)")
        .bind(&members)
        .bind(i32::from(unnamed_days()?))
        .execute(pool)
        .await
        .context("letting the photo uploads go")?;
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

/// The photo keys whose files are to be deleted, sorted: a row that named each left, and none names it now. Changes
/// nothing.
///
/// # Errors
/// The store refuses the read.
pub async fn photos_leaving(pool: &PgPool) -> anyhow::Result<Vec<String>> {
    sqlx::query_scalar("SELECT photo FROM listing.photo_to_delete ORDER BY photo")
        .fetch_all(pool)
        .await
        .context("reading the photos that leave")
}

/// Forgets `photos`, whose files are deleted: how many of them were to be.
///
/// # Errors
/// The store refuses the write.
pub async fn photos_left(pool: &PgPool, photos: &[String]) -> anyhow::Result<u64> {
    let left = sqlx::query("DELETE FROM listing.photo_leaving WHERE photo = ANY($1)")
        .bind(photos)
        .execute(pool)
        .await
        .context("forgetting the photos that left")?;
    Ok(left.rows_affected())
}

/// Runs `erase-owner`: connects as the eraser and closes the members' listings and deletes the listings past their
/// period, or does only what one of the photo flags of `settings` says.
///
/// # Errors
/// The store does not connect, standard input is not a list of photos, or what it runs fails.
pub async fn run(settings: &EraseSettings) -> anyhow::Result<serde_json::Value> {
    let pool = PgPool::connect(&settings.database_url)
        .await
        .context("the listing store does not connect")?;
    if settings.photos {
        return Ok(json!(photos_leaving(&pool).await?));
    }
    if settings.photos_left {
        let photos: Vec<String> = serde_json::from_reader(std::io::stdin())
            .context("standard input is not a JSON list of photos")?;
        return Ok(json!(photos_left(&pool, &photos).await?));
    }
    if settings.shown_photos {
        let mut reads = pool.acquire().await?;
        return Ok(json!(crate::photo::shown_photos(&mut reads, None).await?));
    }
    let erased = erase_owners(&pool, &Contract::load()?, &settings.members, &settings.keep).await?;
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
            "each kind is asked for apart"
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
