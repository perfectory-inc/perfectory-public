//! The one writer of the gzip JSON Lines Bronze objects a collector builds.
//!
//! A collector hands [`JsonLinesWriter::push_group`] its lines a group at a time: one property's
//! 물건상세, one notice, one whole search. The writer gzips each line as it comes, never splits a
//! group, and closes the object it is filling at the first group boundary once the contract's
//! `close_after_seconds` have passed since that object's first group, as Kinesis Data Firehose's
//! buffering interval and the Kafka Connect S3 sink's `rotate.interval.ms` do. Each object closes
//! through the one landing of a file ([`land_file`]) in an ingestion run of its own, so a
//! run killed part way keeps every object it closed; a lane's stop and error paths still call
//! [`JsonLinesWriter::finish`], so what was read is committed. A dry run writes each object under
//! `objects/` of its output directory instead.
//!
//! The lane says only what is its own ([`LineObjects`]): its source, the name of its object number
//! `n` (the lane's key form), whether the key carries the checksum, and what it
//! adds to the request parameters as an object closes. The gzip and the plan are here, once.

use std::io::Write as _;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{ensure, Context};
use chrono::{DateTime, Utc};
use collection_application::ports::BronzeIngestUnitOfWork;
use collection_application::{
    plan_public_data_bulk_file, PublicDataBulkFileIdentity, PublicDataBulkFilePlan,
    PublicDataBulkFilePlanInput,
};
use collection_domain::{build_bronze_content_object_key, IngestionTrigger, SourceCatalogEntry};
use foundation_outbox::ObjectStorageService;
use foundation_shared_kernel::ids::IngestionRunId;
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

use crate::bronze_file_landing::{land_file, write_local_copy, Landing};

/// The writer's contract: when it closes an object.
pub const CONTRACT_JSON: &str =
    include_str!("../../../contracts/lakehouse/bronze-line-objects.contract.json");

const CONTENT_TYPE: &str = "application/gzip";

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

/// What one lane says about the line objects of one run.
pub struct LineObjects<'a> {
    /// The source the objects belong to; upserted with each object.
    pub source: SourceCatalogEntry,
    /// The provider operation the lines answer.
    pub operation: &'a str,
    /// When the run started: every object's `collected_at`, ingest date and snapshot date.
    pub collected_at: DateTime<Utc>,
    /// The provider file id of the run's object number `n` (0 first): the lane's key form. The
    /// object's file name is this id with `.gz`.
    pub file_id: Box<dyn Fn(u32) -> String + Send + Sync + 'a>,
    /// Whether the key carries the object's checksum, so the same lines again are the same
    /// object.
    pub content_qualified: bool,
    /// What the lane adds to the run's and the object's request parameters as an object closes
    /// (an object, or `null` for nothing).
    pub params: Box<dyn Fn() -> JsonValue + Send + Sync + 'a>,
}

/// Where the objects go.
pub enum Target<'a, Uow: ?Sized, Storage: ?Sized> {
    /// Committed to Bronze and recorded in the ledger.
    Live { uow: &'a Uow, storage: &'a Storage },
    /// Planned and written under `objects/` of `output_dir` only.
    DryRun { output_dir: &'a Path },
}

impl<'a, Uow: ?Sized, Storage: ?Sized> Target<'a, Uow, Storage> {
    /// A live run's ledger and store, else a dry run into `output_dir`.
    pub fn of(live: Option<(&'a Uow, &'a Storage)>, output_dir: &'a Path) -> Self {
        match live {
            Some((uow, storage)) => Self::Live { uow, storage },
            None => Self::DryRun { output_dir },
        }
    }
}

/// One object the writer closed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LineObject {
    pub object_key: String,
    pub checksum_sha256: String,
    pub size_bytes: u64,
    pub lines: usize,
    /// Where a dry run wrote it, relative to its output directory.
    pub local_path: Option<String>,
    /// Committed to Bronze (a live run).
    pub written: bool,
    /// Recorded by this run: false when Bronze already held it (a retry of the run, or a
    /// content-qualified key whose same bytes landed before).
    pub new: bool,
    /// The ingestion run that committed it (a live run).
    pub run_id: Option<IngestionRunId>,
}

/// The object being filled.
struct Open {
    gzip: flate2::write::GzEncoder<Vec<u8>>,
    lines: usize,
    since: Instant,
}

/// Writes one lane's JSON Lines objects of one run.
pub struct JsonLinesWriter<'a, Uow: ?Sized, Storage: ?Sized> {
    lane: LineObjects<'a>,
    target: Target<'a, Uow, Storage>,
    close_after: Duration,
    open: Option<Open>,
    closed: Vec<LineObject>,
}

impl<'a, Uow, Storage> JsonLinesWriter<'a, Uow, Storage>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageService + ?Sized,
{
    /// A writer for `lane`'s objects of one run, closing them as the contract says.
    ///
    /// # Errors
    /// Refuses a contract that does not parse.
    pub fn new(lane: LineObjects<'a>, target: Target<'a, Uow, Storage>) -> anyhow::Result<Self> {
        Ok(Self::closing_after(
            lane,
            target,
            Duration::from_secs(close_after_seconds()?),
        ))
    }

    pub(crate) fn closing_after(
        lane: LineObjects<'a>,
        target: Target<'a, Uow, Storage>,
        close_after: Duration,
    ) -> Self {
        Self {
            lane,
            target,
            close_after,
            open: None,
            closed: Vec::new(),
        }
    }

    /// Adds one group of lines to the object being filled, whole, and closes that object when
    /// `close_after_seconds` have passed since its first group.
    ///
    /// # Errors
    /// Refuses a line that holds a newline (it would land as two lines), and fails when the object
    /// that closes cannot be committed.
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
        let open = self.open.get_or_insert_with(|| Open {
            gzip: flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default()),
            lines: 0,
            since: Instant::now(),
        });
        for line in lines {
            let line = line.as_ref();
            ensure!(
                !line.contains('\n'),
                "a JSON Lines line holds a newline (line {} of {})",
                open.lines + 1,
                self.lane.operation
            );
            open.gzip.write_all(line.as_bytes())?;
            open.gzip.write_all(b"\n")?;
            open.lines += 1;
        }
        Ok(())
    }

    /// Closes the object being filled, if any, and returns every object of the run in order.
    ///
    /// # Errors
    /// Fails when the last object cannot be committed.
    pub async fn finish(mut self) -> anyhow::Result<Vec<LineObject>> {
        self.close().await?;
        Ok(self.closed)
    }

    async fn close(&mut self) -> anyhow::Result<()> {
        let Some(open) = self.open.take() else {
            return Ok(());
        };
        let number = u32::try_from(self.closed.len()).context("a run of 2^32 objects")?;
        let bytes = open.gzip.finish()?;
        let lane = &self.lane;
        let file_id = (lane.file_id)(number);
        let at = lane.collected_at;
        let params = (lane.params)();
        let run_params = merged(
            json!({"operation": lane.operation, "object": number, "lines": open.lines}),
            &params,
        );
        let plan = move |run| -> anyhow::Result<PublicDataBulkFilePlan> {
            let mut plan = plan_public_data_bulk_file(PublicDataBulkFilePlanInput {
                source_slug: &lane.source.slug,
                ingest_date: at.date_naive(),
                ingestion_run_id: run,
                identity: PublicDataBulkFileIdentity {
                    operation: lane.operation.to_owned(),
                    provider_file_period: None,
                    provider_snapshot_date: Some(at.date_naive()),
                    provider_file_name: format!("{file_id}.gz"),
                    provider_file_id: file_id,
                    provider_updated_at: None,
                },
                raw_payload: bytes,
                content_type: CONTENT_TYPE.to_owned(),
            })
            .context("failed to plan a Bronze line object")?;
            if lane.content_qualified {
                plan.object_key =
                    build_bronze_content_object_key(&plan.object_key, &plan.checksum_sha256)
                        .with_context(|| {
                            format!("failed to content-qualify {}", plan.object_key.as_str())
                        })?;
            }
            plan.request_params = merged(plan.request_params, &params);
            Ok(plan)
        };
        let object = match &self.target {
            Target::Live { uow, storage } => {
                let landing = Landing {
                    source: &lane.source,
                    trigger: IngestionTrigger::Scheduled,
                    run_params,
                    records: Some(u64::try_from(open.lines)?),
                    provider_file: None,
                    at,
                };
                let landed = land_file(*uow, *storage, landing, plan).await?;
                LineObject {
                    object_key: landed.object_key,
                    checksum_sha256: landed.checksum_sha256,
                    size_bytes: landed.size_bytes,
                    lines: open.lines,
                    local_path: None,
                    written: true,
                    new: landed.new,
                    run_id: Some(landed.run_id),
                }
            }
            Target::DryRun { output_dir } => {
                let plan = plan(IngestionRunId::new(Uuid::new_v4()))?;
                let local = write_local_copy(output_dir, &plan)?;
                LineObject {
                    object_key: plan.object_key.as_str().to_owned(),
                    checksum_sha256: plan.checksum_sha256,
                    size_bytes: plan.size_bytes,
                    lines: open.lines,
                    local_path: Some(local),
                    written: false,
                    new: false,
                    run_id: None,
                }
            }
        };
        self.closed.push(object);
        Ok(())
    }
}

/// `base` with the keys of `extra` added (an `extra` that is not an object adds nothing).
fn merged(mut base: JsonValue, extra: &JsonValue) -> JsonValue {
    if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            base.insert(key.clone(), value.clone());
        }
    }
    base
}

#[cfg(test)]
mod tests;
