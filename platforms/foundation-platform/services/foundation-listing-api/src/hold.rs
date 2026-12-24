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
                owners: None,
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

/// The counts of [`count_for_move`]: numbers alone, no id leaves.
const MOVE_COUNT: &str = "SELECT to_jsonb(counted) FROM (
WITH filled AS (
    SELECT listing_id, version, status, brokerage_id, business_id, owner_member_id,
           CASE WHEN action IS NOT NULL THEN action
                WHEN status = 'paused' AND lag(status) OVER life = 'published' THEN 'pause'
                WHEN status = 'published' AND lag(status) OVER life = 'paused' THEN 'resume' END AS action
      FROM listing.listing_version WINDOW life AS (PARTITION BY listing_id ORDER BY version)
), moved AS (
    SELECT *, count(*) FILTER (WHERE status IN ('published', 'paused', 'closed')) OVER life AS run,
           max(version) FILTER (WHERE status IN ('published', 'paused')) OVER life AS out_at,
           max(version) FILTER (WHERE status = 'closed') OVER life AS closed_at,
           max(version) FILTER (WHERE action = 'pause') OVER life AS paused_at,
           max(version) FILTER (WHERE action = 'resume') OVER life AS resumed_at,
           row_number() OVER (PARTITION BY listing_id ORDER BY version DESC) = 1 AS newest
      FROM filled WINDOW life AS (PARTITION BY listing_id ORDER BY version)
), new AS (
    SELECT *, CASE WHEN run = 0 THEN 'unpublished' WHEN coalesce(closed_at, 0) > coalesce(out_at, 0) THEN 'closed'
                   ELSE 'published' END AS publication,
           CASE WHEN status IN ('draft', 'in_review', 'rejected') THEN status ELSE 'none' END AS revision
      FROM moved
), back AS (
    SELECT *, CASE WHEN revision <> 'none' THEN revision WHEN publication = 'closed' THEN 'closed'
                   WHEN paused_at > greatest(resumed_at, closed_at, 0) THEN 'paused' ELSE 'published' END AS was
      FROM new
), old_shown AS (
    SELECT DISTINCT ON (listing_id) listing_id, status, brokerage_id, business_id, owner_member_id, attributes->>'listing_source' AS source,
           attributes->'real_ownership_verified' = 'true' AS checked
      FROM listing.listing_version WHERE status IN ('published', 'paused', 'closed') ORDER BY listing_id, version DESC
), imported_marks AS (
    SELECT s.listing_id, n.status IN ('draft', 'in_review', 'rejected') AS edited
      FROM old_shown s JOIN new n ON n.listing_id = s.listing_id AND n.newest
     WHERE s.checked AND NOT EXISTS (
        SELECT FROM listing.listing_version r JOIN listing.listing_version p ON p.listing_id = r.listing_id AND p.version = r.version - 1
         WHERE r.listing_id = s.listing_id AND r.status = 'published' AND p.status = 'in_review')
)
SELECT (SELECT count(*) FROM back) AS versions,
       (SELECT count(*) FROM back WHERE was IS DISTINCT FROM status OR (brokerage_id IS NOT NULL AND business_id IS NOT NULL)
            OR (publication = 'unpublished' AND revision = 'none')) AS cannot_move,
       (SELECT count(*) FROM old_shown WHERE status = 'published') AS published_now,
       (SELECT count(*) FROM old_shown WHERE status = 'paused') AS paused_now,
       (SELECT count(*) FROM back WHERE newest AND publication = 'published') AS published_or_paused_after,
       (SELECT count(*) FROM old_shown WHERE status = 'published' AND brokerage_id IS NULL AND business_id IS NULL
            AND owner_member_id IS NULL) AS published_without_organization_or_owner,
       (SELECT count(*) FROM old_shown WHERE status = 'published' AND brokerage_id IS NULL AND business_id IS NULL
            AND owner_member_id IS NOT NULL) AS published_without_organization_with_owner,
       (SELECT count(*) FROM old_shown WHERE status = 'published' AND brokerage_id IS NULL AND business_id IS NULL
            AND source = 'admin') AS published_without_organization_by_admin,
       (SELECT count(*) FROM imported_marks) AS ownership_marks_from_import,
       (SELECT count(*) FROM imported_marks WHERE edited) AS ownership_marks_from_import_being_edited
) AS counted";

/// What the move of the store's versions to their new columns would find, in counts.
///
/// The versions that could not move, the listings published now and after, and those published with no office or
/// business (the old service's staff's apart). The old service's own ownership marks are counted too, and how many
/// of those are being edited. Read-only, stopped after ten seconds. It goes once the old service's last import is counted.
///
/// # Errors
/// The store does not connect or refuses the read, or the read takes too long.
pub async fn count_for_move(pool: &PgPool) -> anyhow::Result<serde_json::Value> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout = '10s'")
        .execute(&mut *tx)
        .await?;
    Ok(sqlx::query_scalar(MOVE_COUNT).fetch_one(&mut *tx).await?)
}

/// Runs `count-for-move`: one JSON line.
///
/// # Errors
/// As [`count_for_move`].
pub async fn run_count(settings: &HoldSettings) -> anyhow::Result<serde_json::Value> {
    let pool = PgPool::connect(&settings.database_url)
        .await
        .context("the listing store does not connect")?;
    count_for_move(&pool).await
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
