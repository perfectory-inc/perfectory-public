//! `run-listing-version-load`: the AWS lane `listing_version_silver_load` (slice 2).
//!
//! The listing store writes each version with its outbox event `listing.version.appended.v1`, which
//! carries the whole version, so this load reads the events and never the store's tables. The
//! versions `silver.listing_version` does not hold yet are appended once each, in one commit; a
//! version the table holds under another event is refused, since both are append-only. Events stay in
//! the outbox after the relay delivers them, so a run sees every version, until the daily erasure run
//! deletes a listing closed past its retention with its events (config/privacy-retention.contract.json
//! `listing_advertisement`). A version the table holds whose event is gone is forgotten: the run
//! appends every version the events still carry once more, then keeps only that file on `main`
//! (`forget_start`, Iceberg's `overwrite`), and snapshot expiry removes the older files.
//!
//! A code change derives every version once more (a changed derivation appends the
//! same source once more under its label): the event log is the one input `code_change::owed`
//! judges, recorded under each code version once, and a reader takes each version's newest load.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::Instant,
};

use anyhow::{ensure, Context};
use foundation_publisher_core::{code_change, lakehouse_data_commit::LakehouseDataCommitter};
use foundation_publisher_silver::{
    duckdb::{params, Connection},
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
};
use foundation_shared_kernel::settings;
use lakehouse_domain::SILVER_LISTING_VERSION;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    map_edit_fold_lane::{commit, target},
    onbid_silver_load::{head, seconds},
};

/// The lane's settings (its contract `env_prefix`).
const ENV: &str = "FOUNDATION_PLATFORM_LISTING_VERSION_LOAD";
/// The input a code change derives once more, whole: the store's version events.
const EVENT_LOG: &str = foundation_listing_api::VERSION_APPENDED;

/// One appended version, as its outbox event carries it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Appended {
    event_id: String,
    listing_id: String,
    version: i64,
    status: String,
    contract: String,
    recorded_at: String,
    listing: Value,
}

/// The version an event's payload carries (`foundation_listing_api::APPEND` writes it).
///
/// # Errors
/// A payload without one of the fields the append writes.
pub(crate) fn appended(event_id: String, payload: &Value) -> anyhow::Result<Appended> {
    let text = |field: &str| {
        payload[field]
            .as_str()
            .map(str::to_owned)
            .with_context(|| format!("event {event_id} carries no {field}"))
    };
    Ok(Appended {
        listing_id: text("listing_id")?,
        version: payload["version"]
            .as_i64()
            .with_context(|| format!("event {event_id} carries no version"))?,
        status: text("status")?,
        contract: text("contract")?,
        recorded_at: text("recorded_at")?,
        listing: payload["listing"].clone(),
        event_id,
    })
}

/// The versions of `events` the table does not hold, given the event each held version came with.
///
/// # Errors
/// A version the table holds under another event: the history is append-only.
pub(crate) fn fresh<'a>(
    held: &BTreeMap<(String, i64), String>,
    events: &'a [Appended],
) -> anyhow::Result<Vec<&'a Appended>> {
    let mut fresh = Vec::new();
    for event in events {
        match held.get(&(event.listing_id.clone(), event.version)) {
            None => fresh.push(event),
            Some(known) => ensure!(
                *known == event.event_id,
                "listing {} version {} is already held from event {known}, not {}; the history is append-only",
                event.listing_id,
                event.version,
                event.event_id
            ),
        }
    }
    Ok(fresh)
}

/// How many versions the table holds whose event is gone: the erasure run deleted their listing.
pub(crate) fn forgotten(held: &BTreeMap<(String, i64), String>, events: &[Appended]) -> usize {
    let carried: BTreeSet<(&str, i64)> = events
        .iter()
        .map(|event| (event.listing_id.as_str(), event.version))
        .collect();
    held.keys()
        .filter(|(listing, version)| !carried.contains(&(listing.as_str(), *version)))
        .count()
}

/// The store's appended versions, oldest first.
async fn events(pool: &sqlx::PgPool) -> anyhow::Result<Vec<Appended>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT event_id::text, payload::text FROM listing.outbox_event WHERE type = $1 \
         ORDER BY occurred_at, event_id",
    )
    .bind(foundation_listing_api::VERSION_APPENDED)
    .fetch_all(pool)
    .await
    .context("failed to read the listing store's version events")?;
    rows.into_iter()
        .map(|(event_id, payload)| {
            let payload: Value = serde_json::from_str(&payload)
                .with_context(|| format!("event {event_id}'s payload is not JSON"))?;
            appended(event_id, &payload)
        })
        .collect()
}

/// The versions the table holds at `snapshot`, each with the event it came from (a version loaded
/// again under a code change comes from the same event).
fn held(
    connection: &Connection,
    snapshot: Option<i64>,
) -> anyhow::Result<BTreeMap<(String, i64), String>> {
    let Some(snapshot) = snapshot else {
        return Ok(BTreeMap::new());
    };
    let mut statement = connection.prepare(&format!(
        "SELECT listing_id, CAST(version AS BIGINT), event_id FROM {}",
        table_at(
            SILVER_LISTING_VERSION.table_name.as_str(),
            lakehouse_infrastructure::SnapshotPin::head(snapshot)
        )?
    ))?;
    let rows = statement.query_map([], |row| Ok(((row.get(0)?, row.get(1)?), row.get(2)?)))?;
    let mut held = BTreeMap::new();
    for row in rows {
        let (key, event): ((String, i64), String) = row?;
        if let Some(other) = held.insert(key.clone(), event.clone()) {
            ensure!(
                other == event,
                "{} holds listing {} version {} from events {other} and {event}",
                SILVER_LISTING_VERSION.table_name,
                key.0,
                key.1
            );
        }
    }
    Ok(held)
}

/// `listing_append`: the fresh versions in the table's columns.
fn stage_rows(
    connection: &Connection,
    rows: &[&Appended],
    batch: &str,
    ingested_at: i64,
) -> anyhow::Result<()> {
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE listing_append (listing_id VARCHAR, version BIGINT, status VARCHAR, \
           published_at TIMESTAMPTZ, updated_at TIMESTAMPTZ, primary_pnu VARCHAR, place_id VARCHAR, \
           contract VARCHAR, recorded_at TIMESTAMPTZ, listing_json VARCHAR, event_id VARCHAR, \
           export_batch_id VARCHAR, ingested_at_utc TIMESTAMPTZ);",
    )?;
    let mut insert = connection.prepare(
        "INSERT INTO listing_append VALUES (?, ?, ?, CAST(? AS TIMESTAMPTZ), CAST(? AS TIMESTAMPTZ), ?, ?, ?, \
           CAST(? AS TIMESTAMPTZ), ?, ?, ?, to_timestamp(?))",
    )?;
    for row in rows {
        let field = |name: &str| row.listing[name].as_str().map(str::to_owned);
        insert.execute(params![
            row.listing_id,
            row.version,
            row.status,
            field("published_at"),
            field("updated_at")
                .with_context(|| format!("event {} carries no updated_at", row.event_id))?,
            field("primary_pnu"),
            field("place_id"),
            row.contract,
            row.recorded_at,
            row.listing.to_string(),
            row.event_id,
            batch,
            ingested_at,
        ])?;
    }
    Ok(())
}

/// Appends the store's versions `silver.listing_version` does not hold.
///
/// # Errors
/// The store, the catalog or the stage cannot be read, a held version came from another event, or the
/// commit is refused.
pub(crate) async fn run() -> anyhow::Result<()> {
    let started = Instant::now();
    let rebuild = code_change::rebuild()?;
    let work = PathBuf::from(settings::required(&format!("{ENV}_OUTPUT_DIR"))?);
    std::fs::create_dir_all(&work)
        .with_context(|| format!("failed to create {}", work.display()))?;
    let pool =
        foundation_publisher_core::ledger_pool::connect(&settings::required("DATABASE_URL")?)
            .await?;
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let committer = LakehouseDataCommitter::from_env().await?;
    let stage = DuckDbParquetStage::open_reading_lakehouse(&work, &LakehouseRead::from_env()?)?;
    let table = SILVER_LISTING_VERSION.table_name;
    let events = events(&pool).await?;
    let table_head = head(&catalog, table).await?;
    let held = held(stage.connection(), table_head)?;
    let forgotten = forgotten(&held, &events);
    let mut new = fresh(&held, &events)?;
    if forgotten > 0 {
        // The forget below keeps only this run's file, so it holds every version still carried.
        new = events.iter().collect();
    }
    let batch = format!("listing-version-load-{}", Uuid::now_v7());
    let mut batches = vec![batch.clone()];
    // shortcut: a code change with no events yet appends nothing and stays unsettled; the store has events.
    let into = if rebuild.is_some() || !new.is_empty() {
        let (shape, recorded) = target(&catalog, &committer, table).await?;
        if rebuild.is_some()
            && code_change::owed(&recorded, std::iter::once(EVENT_LOG), rebuild.as_deref())
        {
            new = events.iter().collect();
            batches.push(code_change::recorded_as(EVENT_LOG, rebuild.as_deref()));
        }
        Some((shape, recorded))
    } else {
        None
    };
    let rederived = batches.len() > 1;
    if let (false, Some((shape, recorded))) = (new.is_empty(), &into) {
        stage_rows(
            stage.connection(),
            &new,
            &batch,
            chrono::Utc::now().timestamp(),
        )?;
        let file = stage.write(
            shape,
            "SELECT * FROM listing_append ORDER BY listing_id, version",
            &format!("silver-listing_version-{batch}"),
        )?;
        commit(&committer, table, file, (&batches, recorded, table_head)).await?;
    }
    if forgotten > 0 {
        let current = u64::try_from(events.len())?;
        if let Some(forget) = committer
            .forget_start(table, !new.is_empty(), current)
            .await?
        {
            catalog.reshape(table, &forget).await?;
        }
    }
    let summary = json!({
        "job": "run-listing-version-load", "engine": "duckdb", "batch": batch, "events": events.len(),
        "appended": new.len(), "forgotten": forgotten, "rederived": rederived, "seconds": seconds(started),
    });
    println!("listing-version-load-summary-json {summary}");
    foundation_publisher_core::pipes::outcome(
        if new.is_empty() && forgotten == 0 {
            "unchanged"
        } else {
            "changed"
        },
        Some(&summary),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event_id: &str, listing_id: &str, version: i64) -> anyhow::Result<Appended> {
        appended(
            event_id.to_owned(),
            &json!({
                "listing_id": listing_id, "version": version, "status": "published",
                "contract": "foundation-platform.listing.v1", "recorded_at": "2026-12-17T08:48:00+00:00",
                "listing": {"listing_id": listing_id, "version": version, "updated_at": "2026-12-17T08:48:00+00:00"},
            }),
        )
    }

    #[test]
    fn only_the_versions_the_table_does_not_hold_are_appended() -> anyhow::Result<()> {
        let events = [
            event("e1", "l1", 1)?,
            event("e2", "l1", 2)?,
            event("e3", "l2", 1)?,
        ];
        let held = BTreeMap::from([(("l1".to_owned(), 1), "e1".to_owned())]);
        let fresh = fresh(&held, &events)?;
        assert_eq!(
            fresh
                .iter()
                .map(|each| each.event_id.as_str())
                .collect::<Vec<_>>(),
            ["e2", "e3"]
        );
        Ok(())
    }

    #[test]
    fn a_held_version_from_another_event_is_refused() -> anyhow::Result<()> {
        let events = [event("e9", "l1", 1)?];
        let held = BTreeMap::from([(("l1".to_owned(), 1), "e1".to_owned())]);
        assert!(fresh(&held, &events).is_err());
        Ok(())
    }

    #[test]
    fn a_held_version_whose_event_is_gone_is_forgotten() -> anyhow::Result<()> {
        let events = [event("e2", "l1", 2)?];
        let held = BTreeMap::from([
            (("l1".to_owned(), 1), "e1".to_owned()),
            (("l1".to_owned(), 2), "e2".to_owned()),
            (("l2".to_owned(), 1), "e3".to_owned()),
        ]);
        assert_eq!(forgotten(&held, &events), 2);
        assert_eq!(forgotten(&held, &[]), 3);
        Ok(())
    }

    #[test]
    fn an_event_without_its_version_is_refused() {
        assert!(appended("e1".to_owned(), &json!({"listing_id": "l1"})).is_err());
    }
}
