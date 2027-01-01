//! What is inside each ZIP of Bronze, read once from the end of the file (`collect.zip`).
//!
//! Which province and which edition a V-World file holds is written only in the names of the files inside it. Its central
//! directory is read with ranged GETs (the record's size places the end, so no `HeadObject` is spent). An object whose bytes
//! could not be fetched is written nowhere, and the next run reads it again.

mod zip_directory;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use anyhow::{bail, Context as _};
use async_trait::async_trait;
use foundation_outbox::R2ObjectStorage;
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde::Serialize;
use sqlx::PgPool;

use zip_directory::{Member, Tail};

/// How many objects are read at a time.
pub const CONCURRENCY: usize = 8;

/// Exact byte ranges of an object. The R2 implementation is one GET per call (plus retries).
#[async_trait]
pub trait ObjectRanges: Send + Sync {
    /// Bytes `[start, end)` of `key`.
    async fn read(&self, key: &str, start: u64, end: u64) -> anyhow::Result<Vec<u8>>;
}

#[async_trait]
impl ObjectRanges for R2ObjectStorage {
    async fn read(&self, key: &str, start: u64, end: u64) -> anyhow::Result<Vec<u8>> {
        if end <= start {
            bail!("empty range {start}..{end} of {key}");
        }
        Ok(self.get_object_range(key, start, end - 1).await?)
    }
}

/// What one object turned out to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Zip(Vec<Member>),
    NotZip(String),
    Unreadable(String),
    /// Its bytes could not be fetched.
    Failed(String),
}

/// Reads one object's directory: the tail, then (only when they lie before it) the ZIP64 end record and the central
/// directory.
pub async fn measure(ranges: &dyn ObjectRanges, key: &str, size: u64) -> Outcome {
    if size == 0 {
        return Outcome::NotZip("an empty object".to_owned());
    }
    let (tail_start, tail_end) = zip_directory::tail_range(size);
    let tail = match fetch(ranges, key, tail_start, tail_end).await {
        Ok(tail) => tail,
        Err(reason) => return Outcome::Failed(reason),
    };
    let mut verdict = zip_directory::read_tail(&tail, tail_start, size);
    if let Tail::Zip64EndAt { offset } = verdict {
        let end = offset + zip_directory::ZIP64_END_RECORD_BYTES;
        verdict = match fetch(ranges, key, offset, end).await {
            Ok(record) => zip_directory::read_zip64_end(&record, offset),
            Err(reason) => return Outcome::Failed(reason),
        };
    }
    let directory = match verdict {
        Tail::Directory(directory) => directory,
        Tail::NotZip(reason) => return Outcome::NotZip(reason),
        Tail::Unreadable(reason) => return Outcome::Unreadable(reason),
        Tail::Zip64EndAt { offset } => {
            return Outcome::Unreadable(format!("a second ZIP64 end record pointer at {offset}"))
        }
    };
    let directory_end = directory.start + directory.size;
    let parsed = if directory.start >= tail_start {
        let from = (directory.start - tail_start) as usize;
        let to = (directory_end - tail_start) as usize;
        zip_directory::read_directory(&tail[from..to], directory)
    } else {
        match fetch(ranges, key, directory.start, directory_end).await {
            Ok(bytes) => zip_directory::read_directory(&bytes, directory),
            Err(reason) => return Outcome::Failed(reason),
        }
    };
    parsed.map_or_else(Outcome::Unreadable, Outcome::Zip)
}

async fn fetch(
    ranges: &dyn ObjectRanges,
    key: &str,
    start: u64,
    end: u64,
) -> Result<Vec<u8>, String> {
    let bytes = ranges
        .read(key, start, end)
        .await
        .map_err(|error| format!("{error:#}"))?;
    if bytes.len() as u64 == end - start {
        Ok(bytes)
    } else {
        Err(format!(
            "asked for {} bytes at {start}, got {}; the size written down may be wrong",
            end - start,
            bytes.len()
        ))
    }
}

/// What one run read.
#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct Summary {
    /// Objects nothing had read.
    pub selected: usize,
    pub zip: usize,
    /// Files inside those ZIPs.
    pub members: usize,
    /// Objects whose bytes did not come; the next run reads them again.
    pub failed: usize,
}

/// Reads every object of `sources` nothing has read, whatever its name says: a load refuses while one of its source's files
/// is unread, and a source may keep other files beside its ZIPs (2026-10-10, an `.xlsx` table definition).
///
/// # Errors
/// The database refuses. An object that cannot be read is counted.
pub async fn read_new(
    tables: &PgPool,
    ranges: &dyn ObjectRanges,
    sources: &BTreeSet<String>,
) -> anyhow::Result<Summary> {
    let unread: Vec<(String, i64)> = sqlx::query_as(
        "SELECT DISTINCT ON (object_key) object_key, bytes FROM collect.received
          WHERE source = ANY($1) AND object_key IS NOT NULL
            AND NOT EXISTS (SELECT FROM collect.zip WHERE zip.object_key = received.object_key)
          ORDER BY object_key",
    )
    .bind(sources.iter().map(String::as_str).collect::<Vec<_>>())
    .fetch_all(tables)
    .await
    .context("cannot select the Bronze objects nothing has read")?;
    let mut summary = Summary {
        selected: unread.len(),
        ..Summary::default()
    };
    let mut read = stream::iter(unread)
        .map(|(key, bytes)| async move {
            let outcome = measure(ranges, &key, u64::try_from(bytes)?).await;
            keep(tables, &key, &outcome).await?;
            anyhow::Ok(outcome)
        })
        .buffer_unordered(CONCURRENCY);
    while let Some(outcome) = read.try_next().await? {
        match outcome {
            Outcome::Zip(members) => {
                summary.zip += 1;
                summary.members += members.len();
            }
            Outcome::Failed(_) => summary.failed += 1,
            Outcome::NotZip(_) | Outcome::Unreadable(_) => {}
        }
    }
    Ok(summary)
}

/// Keeps what the object at `key` turned out to be; what another run kept first stays.
async fn keep(tables: &PgPool, key: &str, outcome: &Outcome) -> anyhow::Result<()> {
    let (word, members, detail) = match outcome {
        Outcome::Zip(members) => {
            let names: Vec<&str> = members.iter().map(|member| member.name.as_str()).collect();
            ("zip", Some(names), None)
        }
        Outcome::NotZip(reason) => ("not_zip", None, Some(reason)),
        Outcome::Unreadable(reason) => ("unreadable", None, Some(reason)),
        Outcome::Failed(reason) => {
            tracing::warn!(key, %reason, "cannot read what is inside");
            return Ok(());
        }
    };
    sqlx::query(
        "INSERT INTO collect.zip (object_key, outcome, members, detail) VALUES ($1, $2, $3, $4)
         ON CONFLICT DO NOTHING",
    )
    .bind(key)
    .bind(word)
    .bind(members)
    .bind(detail)
    .execute(tables)
    .await
    .with_context(|| format!("cannot keep what is inside {key}"))?;
    Ok(())
}
