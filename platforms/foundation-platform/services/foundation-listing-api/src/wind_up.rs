//! The daily standing run's step for the listing store: a listing whose contract with the platform's brokerage is over goes
//! back to its owner, and the listings of an office or business that is over end.
//!
//! First they go back (`entrust`): the day after the contract's last, or when the brokerage itself is over, whose closing
//! ends nothing an owner has it sell; one it took off the market goes back so. One the brokerage listed for an owner who never did ends with its contract. A day
//! without the run shows none of them meanwhile (`visible`), and the next day's gives them back.
//!
//! An office or business is over when it closed for good, or when no one has been in it for the days one who left may
//! come back. One that only stopped, or that its last member left yesterday, writes nothing: whether its listings are out
//! is read each time (`visible`). With the end start the days its papers are kept for. The run is one the trigger lets write nothing else,
//! and a second run changes nothing.
//!
//! Last, it asks of the listings that are out whether they are offered still ([`crate::validity::ask`]).

use anyhow::Context as _;
use foundation_shared_kernel::settings::non_blank;
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    audit::Actor,
    entrust::released_by_program,
    fields::Contract,
    listing::{state::Step, write::ended_by_program},
    validity::{self, Asked},
};

/// `wind-up`'s settings.
#[derive(Debug, clap::Args)]
pub struct WindUpSettings {
    /// The `foundation` database as the listing hold role (`foundation_listing_holder`), its password from
    /// `PGPASSWORD` when the URL has none.
    #[arg(long = "database-url", env = foundation_shared_kernel::settings::names::LISTING_HOLD_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// The days one who left may come back (`after_leave_days` of `config/privacy-retention.contract.json`): an
    /// organization with no one in it for longer is over.
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    pub after_leave_days: u16,
}

/// What a run did: the run prints it as one JSON line.
#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct WoundUp {
    /// The listings whose contract with the brokerage it ended: given back to their owners, or over.
    pub released: usize,
    /// The listings it ended.
    pub closed: usize,
}

/// What `wind-up` did, its two steps in one line.
#[derive(Debug, Serialize)]
pub struct Done {
    #[serde(flatten)]
    wound_up: WoundUp,
    #[serde(flatten)]
    asked: Asked,
}

/// Gives back the listings whose contract is over, then ends every listing of an office or business that is.
///
/// That is one the member service holds closed for good, or empty for longer than `after_leave_days`.
///
/// # Errors
/// The store refuses a read or a write.
pub async fn wind_up(
    pool: &PgPool,
    contract: &Contract,
    after_leave_days: u16,
) -> anyhow::Result<WoundUp> {
    let mut done = WoundUp::default();
    let over: Vec<Uuid> = sqlx::query_scalar(
        "SELECT e.listing_id FROM listing.entrusted e JOIN listing.listing l USING (listing_id) \
           LEFT JOIN member.organization_ending o ON o.organization_id = e.organization_id \
          WHERE (l.publication = 'published' OR (e.from_version IS NOT NULL AND l.closed_reason = 'withdrawn')) \
            AND (EXISTS (SELECT FROM listing.contract_over c WHERE c.listing_id = e.listing_id) \
                 OR (e.from_version IS NOT NULL AND (o.closed OR o.empty_since < now() - make_interval(days => $1)))) \
          ORDER BY e.listing_id",
    )
    .bind(i32::from(after_leave_days))
    .fetch_all(pool)
    .await?;
    for listing_id in over {
        if released_by_program(pool, contract, listing_id).await? {
            done.released += 1;
        }
    }
    let listings: Vec<Uuid> = sqlx::query_scalar(
        "SELECT l.listing_id FROM listing.listing l JOIN member.organization_ending e USING (organization_id) \
         WHERE (e.closed OR e.empty_since < now() - make_interval(days => $1)) \
           AND NOT (l.publication = 'closed' AND l.revision = 'none') ORDER BY l.listing_id",
    )
    .bind(i32::from(after_leave_days))
    .fetch_all(pool)
    .await?;
    for listing_id in listings {
        if ended_by_program(
            pool,
            contract,
            listing_id,
            (Step::WindUp, "wind_up"),
            Actor::Standing,
        )
        .await?
        {
            done.closed += 1;
        }
    }
    Ok(done)
}

/// Runs `wind-up`.
///
/// # Errors
/// The store does not connect, or [`wind_up`] or [`validity::ask`] fails.
pub async fn run(settings: &WindUpSettings) -> anyhow::Result<Done> {
    let pool = PgPool::connect(&settings.database_url)
        .await
        .context("the listing store does not connect")?;
    let contract = Contract::load()?;
    Ok(Done {
        wound_up: wind_up(&pool, &contract, settings.after_leave_days).await?,
        asked: validity::ask(&pool, &contract).await?,
    })
}
