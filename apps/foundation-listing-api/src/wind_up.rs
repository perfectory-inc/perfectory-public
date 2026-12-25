//! The daily standing run's step for the listing store: the listings of an office or business that is over end.
//!
//! It is over when it closed for good, or when no one has been in it for the days one who left may come back. One that
//! only stopped, or that its last member left yesterday, writes nothing: whether its listings are out is read each time
//! (`visible`). With the end start the days its papers are kept for. The run is one the trigger lets write nothing else,
//! and a second run changes nothing.

use anyhow::Context as _;
use foundation_shared_kernel::settings::non_blank;
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    audit::Actor,
    fields::Contract,
    listing::{state::Step, write::ended_by_program},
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
    /// The listings it ended.
    pub closed: usize,
}

/// Ends every listing of an office or business the member service holds closed for good, or empty for longer than
/// `after_leave_days`.
///
/// # Errors
/// The store refuses a read or a write.
pub async fn wind_up(
    pool: &PgPool,
    contract: &Contract,
    after_leave_days: u16,
) -> anyhow::Result<WoundUp> {
    let listings: Vec<Uuid> = sqlx::query_scalar(
        "SELECT l.listing_id FROM listing.listing l JOIN member.organization_ending e USING (organization_id) \
         WHERE (e.closed OR e.empty_since < now() - make_interval(days => $1)) \
           AND NOT (l.publication = 'closed' AND l.revision = 'none') ORDER BY l.listing_id",
    )
    .bind(i32::from(after_leave_days))
    .fetch_all(pool)
    .await?;
    let mut done = WoundUp::default();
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
/// The store does not connect, or [`wind_up`] fails.
pub async fn run(settings: &WindUpSettings) -> anyhow::Result<WoundUp> {
    let pool = PgPool::connect(&settings.database_url)
        .await
        .context("the listing store does not connect")?;
    wind_up(&pool, &Contract::load()?, settings.after_leave_days).await
}
