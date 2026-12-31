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
//!
//! A preview is the same run in one transaction that is rolled back, over what the member service's own preview changed.

use std::collections::BTreeMap;

use anyhow::Context as _;
use foundation_shared_kernel::settings::non_blank;
use serde::Serialize;
use sqlx::{PgConnection, PgPool};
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
    /// Does everything, says how many listings of which organization it changed, and keeps none of it.
    #[arg(long)]
    pub preview: bool,
    /// What the member service's preview closed, which its store does not hold.
    #[arg(long, requires = "preview", num_args = 1..)]
    pub closing: Vec<Uuid>,
    /// What it only stopped: their listings that are out would be seen no more.
    #[arg(long, requires = "preview", num_args = 1..)]
    pub stopping: Vec<Uuid>,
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

/// What a run would do.
#[derive(Debug, Serialize)]
pub struct Preview {
    /// The counts the run would print.
    #[serde(flatten)]
    done: Done,
    /// How many listings of each organization would end, or be seen no more.
    pub organizations: BTreeMap<Uuid, i64>,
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
    Ok(
        settle(&mut *pool.acquire().await?, contract, after_leave_days, &[])
            .await?
            .0,
    )
}

/// [`wind_up`], `closing` held closed too, and how many listings of each organization it ended.
async fn settle(
    store: &mut PgConnection,
    contract: &Contract,
    after_leave_days: u16,
    closing: &[Uuid],
) -> anyhow::Result<(WoundUp, BTreeMap<Uuid, i64>)> {
    let mut done = WoundUp::default();
    let mut ended = BTreeMap::new();
    // Each organization is asked about once, and no listing asks again: the view reads the roster and who is there.
    let over: Vec<Uuid> = sqlx::query_scalar(
        "SELECT organization_id FROM member.organization_ending \
          WHERE closed OR empty_since < now() - make_interval(days => $1)",
    )
    .bind(i32::from(after_leave_days))
    .fetch_all(&mut *store)
    .await?;
    let theirs_again: Vec<Uuid> = sqlx::query_scalar(
        "SELECT e.listing_id FROM listing.entrusted e JOIN listing.listing l USING (listing_id) \
          WHERE (l.publication = 'published' OR (e.from_version IS NOT NULL AND l.closed_reason = 'withdrawn')) \
            AND (l.contract_ends_on < listing.today() OR (e.from_version IS NOT NULL AND e.organization_id = ANY($1))) \
          ORDER BY e.listing_id",
    )
    .bind(&over)
    .fetch_all(&mut *store)
    .await?;
    for listing_id in theirs_again {
        if released_by_program(&mut *store, contract, listing_id).await? {
            done.released += 1;
        }
    }
    let listings: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT listing_id, organization_id FROM listing.listing WHERE organization_id = ANY($1) \
           AND NOT (publication = 'closed' AND revision = 'none') ORDER BY listing_id",
    )
    .bind([&over[..], closing].concat())
    .fetch_all(&mut *store)
    .await?;
    for (listing_id, organization_id) in listings {
        if ended_by_program(
            &mut *store,
            contract,
            listing_id,
            (Step::WindUp, "wind_up"),
            Actor::Standing,
        )
        .await?
        {
            done.closed += 1;
            *ended.entry(organization_id).or_default() += 1;
        }
    }
    Ok((done, ended))
}

/// What the run would do, none of it kept.
///
/// # Errors
/// As the run's.
pub async fn preview(
    pool: &PgPool,
    contract: &Contract,
    after_leave_days: u16,
    (closing, stopping): (&[Uuid], &[Uuid]),
) -> anyhow::Result<Preview> {
    let mut tx = pool.begin().await?;
    let unseen: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT organization_id, count(*) FROM listing.listing \
         WHERE organization_id = ANY($1) AND publication = 'published' GROUP BY organization_id",
    )
    .bind(stopping)
    .fetch_all(&mut *tx)
    .await?;
    let (wound_up, mut organizations) =
        settle(&mut tx, contract, after_leave_days, closing).await?;
    organizations.extend(unseen);
    let asked = validity::ask(&mut *tx, contract).await?;
    tx.rollback().await?;
    Ok(Preview {
        done: Done { wound_up, asked },
        organizations,
    })
}

/// Runs `wind-up`: what it did, or its preview.
///
/// # Errors
/// The store does not connect, or [`wind_up`] or [`validity::ask`] fails.
pub async fn run(settings: &WindUpSettings) -> anyhow::Result<serde_json::Value> {
    let pool = PgPool::connect(&settings.database_url)
        .await
        .context("the listing store does not connect")?;
    let contract = Contract::load()?;
    let days = settings.after_leave_days;
    if settings.preview {
        let changed = (&settings.closing[..], &settings.stopping[..]);
        let preview = preview(&pool, &contract, days, changed).await?;
        return Ok(serde_json::to_value(preview)?);
    }
    Ok(serde_json::to_value(Done {
        wound_up: wind_up(&pool, &contract, days).await?,
        asked: validity::ask(&pool, &contract).await?,
    })?)
}
