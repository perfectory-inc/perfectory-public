//! The gzip JSON Lines objects a collector builds.
//!
//! A collector hands [`JsonLinesWriter::push_group`] its lines a group at a time: one property's 물건상세, one notice. The
//! writer gzips each line as it comes, never splits a group, and closes the object it is filling at the first group boundary
//! once the contract's `close_after_seconds` have passed since that object's first group, as Kinesis Data Firehose's
//! buffering interval and the Kafka Connect S3 sink's `rotate.interval.ms` do. Each object lands as it closes, so a run
//! killed part way keeps every object it closed; a lane's stop and error paths still call [`JsonLinesWriter::finish`], so
//! what was read lands.

use std::{
    io::Write as _,
    sync::OnceLock,
    time::{Duration, Instant},
};

use anyhow::{ensure, Context as _};
use collection_domain::build_bronze_file_key;
use flate2::{write::GzEncoder, Compression};
use foundation_shared_kernel::Sha256Hex;
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};

use crate::received::{Came, Landed, Ledger};

/// The writer's contract: when it closes an object.
pub const CONTRACT_JSON: &str =
    include_str!("../../../contracts/lakehouse/bronze-line-objects.contract.json");

#[derive(Debug, Deserialize)]
struct Contract {
    close_after_seconds: u64,
}

/// The contract's `close_after_seconds`: how long an object stays open after its first group.
///
/// # Errors
/// Refuses a contract that does not parse or names no positive interval.
pub fn close_after_seconds() -> anyhow::Result<u64> {
    static SECONDS: OnceLock<Result<u64, String>> = OnceLock::new();
    SECONDS
        .get_or_init(|| {
            let contract: Contract = serde_json::from_str(CONTRACT_JSON)
                .map_err(|error| format!("bronze-line-objects.contract.json: {error}"))?;
            if contract.close_after_seconds == 0 {
                return Err(
                    "bronze-line-objects.contract.json names no close_after_seconds".into(),
                );
            }
            Ok(contract.close_after_seconds)
        })
        .clone()
        .map_err(anyhow::Error::msg)
}

/// An object being filled.
struct Open {
    gzip: GzEncoder<Vec<u8>>,
    lines: usize,
    since: Instant,
}

impl Open {
    fn new() -> Self {
        Self {
            gzip: GzEncoder::new(Vec::new(), Compression::default()),
            lines: 0,
            since: Instant::now(),
        }
    }

    fn push(&mut self, line: &str) -> anyhow::Result<()> {
        self.lines += 1;
        ensure!(
            !line.contains('\n'),
            "the line {} holds a newline: it would be two",
            self.lines
        );
        self.gzip.write_all(line.as_bytes())?;
        self.gzip.write_all(b"\n")?;
        Ok(())
    }
}

/// `lines` as one gzip JSON Lines object.
///
/// # Errors
/// There is none, or one holds a newline.
pub fn gzipped(lines: &[String]) -> anyhow::Result<Vec<u8>> {
    ensure!(!lines.is_empty(), "there is no line to land");
    let mut open = Open::new();
    for line in lines {
        open.push(line)?;
    }
    Ok(open.gzip.finish()?)
}

/// Lands one gzip JSON Lines object of the answers of `operation`, named by `id` and its bytes; as `item` when it holds only
/// that. `said` is what else is known of it.
///
/// # Errors
/// `id` makes no key, or the ledger or the store refuses.
pub async fn land(
    ledger: &Ledger<'_>,
    operation: &str,
    id: &str,
    item: Option<String>,
    mut said: JsonValue,
    object: Vec<u8>,
) -> anyhow::Result<Landed> {
    said["operation"] = json!(operation);
    let sha256 = Sha256Hex::of(&object);
    let key = build_bronze_file_key(&ledger.source, operation, id, "gz", Some(sha256.as_str()))?;
    let came = Came {
        item,
        key: key.as_str().to_owned(),
        content_type: "application/gzip".to_owned(),
        day: None,
        said,
    };
    ledger.land(came, object).await
}

/// Writes the JSON Lines objects of one run, each of many answers.
pub struct JsonLinesWriter<'a> {
    ledger: Ledger<'a>,
    /// The provider operation the lines answer.
    operation: String,
    /// What object number `n` (0 first) is called in its key.
    id: Box<dyn Fn(u32) -> String + Send + Sync + 'a>,
    close_after: Duration,
    open: Option<Open>,
    closed: Vec<Landed>,
}

impl<'a> JsonLinesWriter<'a> {
    /// A writer of `operation`'s lines that closes an object when the contract says.
    ///
    /// # Errors
    /// Refuses a contract that does not parse.
    pub fn new(
        ledger: Ledger<'a>,
        operation: &str,
        id: impl Fn(u32) -> String + Send + Sync + 'a,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            ledger,
            operation: operation.to_owned(),
            id: Box::new(id),
            close_after: Duration::from_secs(close_after_seconds()?),
            open: None,
            closed: Vec::new(),
        })
    }

    /// Adds one group of lines to the object being filled, whole, and closes that object when `close_after_seconds` have
    /// passed since its first group.
    ///
    /// # Errors
    /// Refuses a line that holds a newline, and fails when the object that closes does not land.
    pub async fn push_group<L: AsRef<str>>(&mut self, lines: &[L]) -> anyhow::Result<()> {
        self.fill(lines)?;
        if self.is_due() {
            self.close().await?;
        }
        Ok(())
    }

    /// [`Self::push_group`] for objects that belong together: `lines[n]` go to `writers[n]`, and when one is to close all of
    /// them do, in their order, so an object of a later writer never stands without the earlier ones'.
    ///
    /// # Errors
    /// As [`Self::push_group`].
    pub async fn push_together<L: AsRef<str>>(
        writers: &mut [Self],
        lines: &[Vec<L>],
    ) -> anyhow::Result<()> {
        for (writer, lines) in writers.iter_mut().zip(lines) {
            writer.fill(lines)?;
        }
        if writers.iter().any(Self::is_due) {
            for writer in writers {
                writer.close().await?;
            }
        }
        Ok(())
    }

    /// Whether the object being filled has been open for `close_after_seconds`.
    fn is_due(&self) -> bool {
        let open = self.open.as_ref();
        open.is_some_and(|open| open.since.elapsed() >= self.close_after)
    }

    fn fill<L: AsRef<str>>(&mut self, lines: &[L]) -> anyhow::Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        let open = self.open.get_or_insert_with(Open::new);
        for line in lines {
            let pushed = open.push(line.as_ref());
            pushed.with_context(|| format!("an answer of {}", self.operation))?;
        }
        Ok(())
    }

    /// Closes the object being filled, if any, and returns every object of the run in order.
    ///
    /// # Errors
    /// The last object does not land.
    pub async fn finish(mut self) -> anyhow::Result<Vec<Landed>> {
        self.close().await?;
        Ok(self.closed)
    }

    async fn close(&mut self) -> anyhow::Result<()> {
        let Some(open) = self.open.take() else {
            return Ok(());
        };
        let number = u32::try_from(self.closed.len()).context("a run of 2^32 objects")?;
        let id = (self.id)(number);
        let object = open.gzip.finish()?;
        let landed = land(
            &self.ledger,
            &self.operation,
            &id,
            None,
            JsonValue::Null,
            object,
        );
        self.closed.push(landed.await?);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
