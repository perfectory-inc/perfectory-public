//! The lakehouse copy the list reads (root ADR-0658 §1: lists and counts read the lakehouse, slice 5).
//!
//! The public rows of `silver.listing_version` ([`crate::shown`] over the table at its head), held in a
//! `DuckDB` stage the service opens with its own catalog principal. A list asks the catalog for the
//! table's head at most once every [`CHECKED_FOR`] and builds the copy again when it moved, so a
//! version the load lane appended is listed within that much of its commit.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Context;
use foundation_publisher_core::lakehouse_catalog::catalog_from_env;
use foundation_publisher_silver::{
    duckdb::params,
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
    place_identity_stage::head,
};
use lakehouse_domain::SILVER_LISTING_VERSION;
use lakehouse_infrastructure::{IcebergRestCatalog, SnapshotPin};
use serde_json::Value;

/// How long a head the catalog answered is trusted: a list sees the lane's commit within this.
const CHECKED_FOR: Duration = Duration::from_secs(30);

/// One page of the public listings, newest id first.
pub struct Page {
    /// The listings, each its version's whole document.
    pub listings: Vec<Value>,
    /// How many public listings there are.
    pub number_matched: u64,
}

/// The copy, and what it was built from.
pub struct ListingCopy {
    catalog: IcebergRestCatalog,
    read: Arc<LakehouseRead>,
    work: PathBuf,
    held: tokio::sync::Mutex<Held>,
}

#[derive(Default)]
struct Held {
    snapshot: Option<i64>,
    checked: Option<Instant>,
    stage: Option<Arc<Mutex<DuckDbParquetStage>>>,
}

impl ListingCopy {
    /// The copy from the environment: the catalog principal's client and a working directory.
    ///
    /// # Errors
    /// A catalog setting is missing or the catalog refuses the client.
    pub async fn from_env(work: PathBuf) -> anyhow::Result<Self> {
        Ok(Self {
            catalog: catalog_from_env().await?,
            read: Arc::new(LakehouseRead::from_env()?),
            work,
            held: tokio::sync::Mutex::default(),
        })
    }

    /// The public listings after `after` (an id), at most `limit` of them.
    ///
    /// # Errors
    /// The catalog or the table cannot be read.
    pub async fn page(&self, after: Option<String>, limit: u32) -> anyhow::Result<Page> {
        let Some(stage) = self.fresh().await? else {
            return Ok(Page {
                listings: Vec::new(),
                number_matched: 0,
            });
        };
        tokio::task::spawn_blocking(move || -> anyhow::Result<Page> {
            let (number_matched, rows) = read(
                &*stage
                    .lock()
                    .map_err(|_| anyhow::anyhow!("the listing copy's lock is poisoned"))?,
                after.as_deref(),
                limit,
            )?;
            Ok(Page {
                listings: rows
                    .iter()
                    .map(|json| serde_json::from_str(json))
                    .collect::<Result<_, _>>()?,
                number_matched,
            })
        })
        .await?
    }

    /// The copy at the table's head, built again when the head moved; `None` while the table has no
    /// snapshot.
    async fn fresh(&self) -> anyhow::Result<Option<Arc<Mutex<DuckDbParquetStage>>>> {
        let mut held = self.held.lock().await;
        if held.checked.is_some_and(|at| at.elapsed() < CHECKED_FOR) {
            return Ok(held.stage.clone());
        }
        let table = SILVER_LISTING_VERSION.table_name;
        let snapshot = head(&self.catalog, table).await?;
        if snapshot != held.snapshot || held.stage.is_none() {
            held.stage = match snapshot {
                None => None,
                Some(id) => {
                    let (read, work) = (Arc::clone(&self.read), self.work.clone());
                    let stage =
                        tokio::task::spawn_blocking(move || build(&read, &work, id)).await??;
                    Some(Arc::new(Mutex::new(stage)))
                }
            };
            held.snapshot = snapshot;
        }
        held.checked = Some(Instant::now());
        Ok(held.stage.clone())
    }
}

/// How many rows `shown` holds, and its rows after `after`, at most `limit`.
fn read(
    stage: &DuckDbParquetStage,
    after: Option<&str>,
    limit: u32,
) -> anyhow::Result<(u64, Vec<String>)> {
    let connection = stage.connection();
    let number_matched =
        connection.query_row("SELECT count(*) FROM shown", [], |row| row.get(0))?;
    let mut statement = connection.prepare(
        "SELECT listing_json FROM shown WHERE ?1 IS NULL OR listing_id < ?1 \
         ORDER BY listing_id DESC LIMIT ?2",
    )?;
    let rows = statement
        .query_map(params![after, limit], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok((number_matched, rows))
}

/// A stage holding `shown`: the public rows of the table at `snapshot`.
fn build(
    read: &LakehouseRead,
    work: &std::path::Path,
    snapshot: i64,
) -> anyhow::Result<DuckDbParquetStage> {
    let stage = DuckDbParquetStage::open_reading_lakehouse(work, read)?;
    let versions = table_at(
        SILVER_LISTING_VERSION.table_name.as_str(),
        SnapshotPin::head(snapshot),
    )?;
    stage
        .connection()
        .execute_batch(&format!(
            "CREATE TABLE shown AS SELECT listing_id, listing_json FROM ({})",
            crate::shown(&versions, "")
        ))
        .context("the listing copy did not build")?;
    Ok(stage)
}

#[cfg(test)]
mod tests {
    use foundation_publisher_silver::duckdb::Connection;

    /// The public rule on `DuckDB`, as the copy runs it: a draft never hides a published version,
    /// a close does, and a listing published again shows its newest.
    #[test]
    fn the_copy_shows_what_the_public_sees() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE versions AS SELECT * FROM (VALUES
                ('a', 1, 'published'), ('a', 2, 'draft'),
                ('b', 1, 'published'), ('b', 2, 'closed'),
                ('c', 1, 'closed'), ('c', 2, 'published'), ('c', 3, 'published'),
                ('d', 1, 'draft')
            ) AS v(listing_id, version, status)",
        )?;
        let mut statement = connection.prepare(&format!(
            "SELECT listing_id, version FROM ({}) ORDER BY listing_id",
            crate::shown("versions", "")
        ))?;
        let shown = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i32>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(shown, [("a".to_owned(), 1), ("c".to_owned(), 3)]);
        Ok(())
    }
}
