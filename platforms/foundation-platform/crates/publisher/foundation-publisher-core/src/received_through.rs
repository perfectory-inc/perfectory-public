//! How far a table has read what was received.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Context as _;
use foundation_shared_kernel::settings;
use sqlx::PgPool;

use crate::ledger_pool;

/// The snapshot summary field a load says it in: each source to the newest received record (`collect.received`) whose file the
/// table holds, a JSON object.
///
/// A load reads the oldest first, so what a later record brought is not in the table; a file it could not take fails its run. A
/// commit that reads no source (a compaction, a staff edit), or sets an older edition under those held, leaves the field out: a
/// source stands where the nearest commit before it that names the source says.
pub const RECEIVED_THROUGH_PROPERTY: &str = "foundation.received-through";

const RECEIVED: &str = "bronze/source=";

/// The field and its value for a table that holds `files`; none when none of them is a received file.
///
/// # Errors
/// `DATABASE_URL` is unset, or the ledger cannot be read.
pub async fn received_through<'a>(
    files: impl Iterator<Item = &'a str>,
) -> anyhow::Result<Option<(String, String)>> {
    let files: Vec<&str> = files.filter(|file| file.starts_with(RECEIVED)).collect();
    if files.is_empty() {
        return Ok(None);
    }
    let ledger = ledger_pool::connect(&settings::required("DATABASE_URL")?)
        .await
        .context("failed to connect to the Bronze ledger (DATABASE_URL)")?;
    let newest = newest_records(&ledger, &files).await;
    ledger.close().await;
    let newest = newest?;
    Ok(if newest.is_empty() {
        None
    } else {
        let value = serde_json::to_string(&newest)?;
        Some((RECEIVED_THROUGH_PROPERTY.to_owned(), value))
    })
}

/// The newest record of each source that brought one of `files`, as tables record them (`code_change::recorded_as`).
///
/// # Errors
/// The ledger cannot be read.
pub async fn newest_records(
    ledger: &PgPool,
    files: &[&str],
) -> anyhow::Result<BTreeMap<String, String>> {
    let files: Vec<&str> = files
        .iter()
        .map(|file| file.split_once('@').map_or(*file, |(file, _)| file))
        .collect();
    let sources: BTreeSet<&str> = files
        .iter()
        .filter_map(|file| file.strip_prefix(RECEIVED)?.split_once('/'))
        .map(|(source, _)| source)
        .collect();
    let newest: Vec<(String, String)> = sqlx::query_as(
        "SELECT source, max(record) FROM collect.landed
          WHERE source = ANY($1) AND landing = ANY($2)
          GROUP BY source",
    )
    .bind(sources.into_iter().collect::<Vec<_>>())
    .bind(files)
    .fetch_all(ledger)
    .await
    .context("failed to read how far the table has read the ledger")?;
    Ok(newest.into_iter().collect())
}
