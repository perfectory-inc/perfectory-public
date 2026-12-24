//! The daily standing run's step for the listing store: the listings of an office or business closed for good end.
//!
//! One that only stopped writes nothing: whether its listings are out is read each time (`visible`). One closed does not
//! come back, so its listings end with it, and the days its papers are kept for start. The run is one the trigger lets
//! write nothing else, and a second run changes nothing.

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
}

/// What a run did: the run prints it as one JSON line.
#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct WoundUp {
    /// The listings it ended.
    pub closed: usize,
}

/// Ends every listing of an office or business the member service holds closed for good.
///
/// # Errors
/// The store refuses a read or a write.
pub async fn wind_up(pool: &PgPool, contract: &Contract) -> anyhow::Result<WoundUp> {
    let listings: Vec<Uuid> = sqlx::query_scalar(
        "SELECT l.listing_id FROM listing.listing l JOIN member.organization_standing s USING (organization_id) \
         WHERE s.standing = 'closed' AND NOT (l.publication = 'closed' AND l.revision = 'none') ORDER BY l.listing_id",
    )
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
    wind_up(&pool, &Contract::load()?).await
}
