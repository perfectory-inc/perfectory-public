//! A lane whose files are its partitions, one a release: the plan says which releases Bronze lacks, and a run of
//! partitions receives exactly those.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{ensure, Context as _};
use async_trait::async_trait;
use chrono::Utc;
use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_core::{ledger_pool, pipes};
use foundation_shared_kernel::settings;
use serde_json::{json, Value as JsonValue};
use sqlx::PgPool;

use crate::{
    bronze::{objects_of, Bronze},
    bronze_object_members::{self, RunConfig},
    bronze_object_storage::{
        live_write_bronze_object_storage_from_env,
        live_write_bronze_streaming_object_storage_from_env,
    },
    content_spool::SpoolDir,
    mode::releases::{distinct, newest_first, receive, within, Catalogue, Listed, Spool},
    run::waits_for_the_owner,
    seen::Seen,
    sources,
    spec::{Dataset, Limits, Spec},
};

/// The settings of the engine's commands: `FOUNDATION_PLATFORM_COLLECT_<name>`.
const PREFIX: &str = "FOUNDATION_PLATFORM_COLLECT";
/// The status of a release the provider no longer lists: no run can receive it, so its partition is dropped (lanes.py).
const UNLISTED: &str = "unlisted";

/// One listed file and the dataset that lists it.
#[derive(Clone, Copy)]
pub struct Named<'a> {
    pub spec: &'a Spec,
    pub dataset: &'a Dataset,
    pub file: &'a Listed,
}

/// The provider's own download agent, for the files it gives no other way. It lands what it receives itself.
#[async_trait]
pub trait Agent: Send + Sync {
    /// Receives `files` and returns, by release, the SHA-256 it landed or why it did not.
    async fn receive(&self, files: &[Named<'_>]) -> anyhow::Result<Received>;
}

/// What became of each release a run asked for: the SHA-256 that landed, or why none did.
pub type Received = BTreeMap<String, Result<String, String>>;

/// One dataset with what its provider lists and what Bronze holds of it.
struct Shelf<'a> {
    dataset: &'a Dataset,
    files: Vec<Listed>,
    seen: Seen,
}

struct Lane {
    spec: Spec,
    from: Box<dyn Catalogue>,
    pool: PgPool,
}

impl Lane {
    async fn from_env() -> anyhow::Result<Self> {
        let (spec, make) = sources::named(&settings::required(&format!("{PREFIX}_SOURCE"))?)?;
        let from = make.catalogue(&spec)?;
        let pool = ledger_pool::connect(&settings::required("DATABASE_URL")?).await?;
        Ok(Self { spec, from, pool })
    }

    /// The lane's datasets, or only those of `named` when it names any of them (the lane may have changed since).
    fn datasets(&self, named: Option<&str>) -> anyhow::Result<Vec<&Dataset>> {
        let mut datasets = self
            .spec
            .selected(&settings::required(&format!("{PREFIX}_DATASETS"))?)?;
        let named: BTreeSet<&str> = named
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .collect();
        if datasets
            .iter()
            .any(|dataset| named.contains(dataset.slug.as_str()))
        {
            datasets.retain(|dataset| named.contains(dataset.slug.as_str()));
        }
        Ok(datasets)
    }

    async fn shelves<'a>(&'a self, datasets: Vec<&'a Dataset>) -> anyhow::Result<Vec<Shelf<'a>>> {
        let mut shelves = Vec::new();
        for dataset in datasets {
            shelves.push(Shelf {
                dataset,
                files: self.from.list(dataset).await?,
                seen: Seen::load(&self.pool, &self.spec.bronze_source(dataset)?).await?,
            });
        }
        distinct(shelves.iter().flat_map(|shelf| &shelf.files))?;
        Ok(shelves)
    }
}

/// `collect-plan`: the releases Bronze lacks, the last uploaded first, as many as one run takes.
///
/// # Errors
/// The settings are wrong, a list cannot be read, or the ledger is out of reach.
pub async fn plan() -> anyhow::Result<()> {
    let lane = Lane::from_env().await?;
    let limits = lane
        .spec
        .releases
        .context("source.yaml says no limits of one run")?;
    let by_agent = settings::one(&format!("{PREFIX}_MAX_TASK_FILES"))?
        .map(|count| count.trim().parse::<usize>())
        .transpose()
        .with_context(|| format!("{PREFIX}_MAX_TASK_FILES is not a whole number"))?
        .unwrap_or(0);
    let shelves = lane.shelves(lane.datasets(None)?).await?;
    let summary = planned(&lane.spec, &shelves, limits, by_agent)?;
    pipes::outcome("unchanged", Some(&summary));
    Ok(())
}

/// The plan's report: `files` and `task_files` (the agent's) to receive, the dataset of each (`endpoints`), and what
/// Bronze lacks of everything listed, before any limit (`unfetched`), which the lane's check holds to its bound.
fn planned(
    spec: &Spec,
    shelves: &[Shelf<'_>],
    limits: Limits,
    by_agent: usize,
) -> anyhow::Result<JsonValue> {
    let mut lacking: Vec<Named<'_>> = shelves
        .iter()
        .flat_map(|shelf| {
            shelf
                .files
                .iter()
                .filter(|file| file.held(&shelf.seen).is_none())
                .map(|file| Named {
                    spec,
                    dataset: shelf.dataset,
                    file,
                })
        })
        .collect();
    newest_first(&mut lacking, |named| named.file);
    let (agent, direct): (Vec<_>, Vec<_>) = lacking
        .iter()
        .copied()
        .partition(|named| named.file.by_agent);
    let direct = within(
        &direct,
        limits.new_bytes_per_run.unwrap_or(u64::MAX),
        |named| named.file,
    );
    let agent = &agent[..by_agent.min(agent.len())];
    let largest = agent
        .iter()
        .map(|named| named.file.bytes)
        .max()
        .unwrap_or(0);
    ensure!(
        largest <= limits.agent_file_bytes,
        "the download agent is asked for a file of {largest} bytes, over the {} one may be",
        limits.agent_file_bytes
    );
    let mut endpoints = BTreeMap::<&str, Vec<String>>::new();
    for named in direct.iter().chain(agent) {
        endpoints
            .entry(&named.dataset.slug)
            .or_default()
            .push(named.file.release());
    }
    let mut unfetched = BTreeMap::<String, Vec<&Listed>>::new();
    for named in &lacking {
        unfetched
            .entry(spec.bronze_source(named.dataset)?)
            .or_default()
            .push(named.file);
    }
    let unfetched: BTreeMap<_, _> = unfetched
        .into_iter()
        .map(|(source, files)| {
            let report = json!({
                "files": files.len(),
                "bytes": files.iter().map(|file| file.bytes).sum::<u64>(),
                // None orders first, so an undated file is the oldest.
                "oldest_listed": files.iter().map(|file| file.uploaded).min().flatten(),
                "lacking": files.iter().map(|file| json!({"release": file.release(), "listed": file.uploaded,
                    "bytes": file.bytes, "task": file.by_agent})).collect::<Vec<_>>(),
            });
            (source, report)
        })
        .collect();
    let releases = |files: &[Named<'_>]| -> Vec<String> {
        files.iter().map(|named| named.file.release()).collect()
    };
    Ok(json!({
        "files": releases(direct),
        "task_files": releases(agent),
        "endpoints": endpoints,
        "unfetched": unfetched,
    }))
}

/// `collect-files`: receives the releases `FOUNDATION_PLATFORM_COLLECT_FILE_IDS` names, by download or by `agent`, and
/// measures what is inside the new ZIPs. A release that failed is in the report, not an error: the step fails the run.
///
/// # Errors
/// The settings are wrong, a list cannot be read, or the ledger or the store is out of reach.
pub async fn files(agent: Option<&dyn Agent>) -> anyhow::Result<()> {
    let lane = Lane::from_env().await?;
    let wanted: BTreeSet<String> = settings::required(&format!("{PREFIX}_FILE_IDS"))?
        .split(',')
        .map(|release| release.trim().to_owned())
        .filter(|release| !release.is_empty())
        .collect();
    let endpoints = settings::one(&format!("{PREFIX}_FILE_ENDPOINTS"))?;
    let mut shelves = lane.shelves(lane.datasets(endpoints.as_deref())?).await?;
    for shelf in &mut shelves {
        shelf.files.retain(|file| wanted.contains(&file.release()));
    }
    shelves.retain(|shelf| !shelf.files.is_empty());
    let received = match received(&lane, &shelves, agent).await {
        Ok(received) => received,
        Err(error) if waits_for_the_owner(&error) => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut report: BTreeMap<String, JsonValue> = wanted
        .into_iter()
        .map(|release| (release, json!({"status": UNLISTED})))
        .collect();
    let mut sources = BTreeSet::new();
    for shelf in &shelves {
        let source = lane.spec.bronze_source(shelf.dataset)?;
        let mut seen = Seen::load(&lane.pool, &source).await?;
        for file in &shelf.files {
            // Bytes Bronze held already land no new row to load.
            if let Some(Ok(sha256)) = received.get(&file.release()) {
                seen.note(&file.item(), sha256, Utc::now()).await?;
            }
        }
        let objects = objects_of(
            &lane.pool,
            &source,
            shelf.files.iter().filter_map(|file| file.held(&seen)),
        )
        .await?;
        for file in &shelf.files {
            let held = file
                .held(&seen)
                .and_then(|sha256| Some((sha256, objects.get(sha256)?)));
            let release = file.release();
            let result = held.map_or_else(
                || {
                    let why = match received.get(&release) {
                        Some(Err(why)) => why.as_str(),
                        _ => "the release did not land",
                    };
                    json!({"status": "failed", "error": why})
                },
                |(sha256, object)| {
                    let before = file.held(&shelf.seen).is_some();
                    json!({"status": if before { "skipped_existing" } else { "succeeded" }, "object_key": object.key,
                           "size_bytes": object.bytes, "checksum_sha256": sha256, "error": null})
                },
            );
            if held.is_some() {
                sources.insert(source.clone());
            }
            report.insert(release, result);
        }
    }
    let measured = if sources.is_empty() {
        None
    } else {
        Some(measured(&sources).await?)
    };
    let landed = report.values().any(|file| file["status"] == "succeeded");
    pipes::outcome(
        if landed { "changed" } else { "unchanged" },
        Some(&json!({"files": report, "measured": measured})),
    );
    Ok(())
}

/// Receives the files of `shelves` Bronze lacks.
async fn received(
    lane: &Lane,
    shelves: &[Shelf<'_>],
    agent: Option<&dyn Agent>,
) -> anyhow::Result<Received> {
    if let Some(agent) = agent {
        let files: Vec<Named<'_>> = shelves
            .iter()
            .flat_map(|shelf| {
                let lacked = |file: &&Listed| file.held(&shelf.seen).is_none();
                shelf.files.iter().filter(lacked).map(|file| Named {
                    spec: &lane.spec,
                    dataset: shelf.dataset,
                    file,
                })
            })
            .collect();
        return if files.is_empty() {
            Ok(Received::new())
        } else {
            agent.receive(&files).await
        };
    }
    let work = PathBuf::from(settings::required(&format!("{PREFIX}_OUTPUT_DIR"))?);
    let mut failed = Received::new();
    for shelf in shelves {
        let lacked: Vec<Listed> = shelf
            .files
            .iter()
            .filter(|file| file.held(&shelf.seen).is_none())
            .cloned()
            .collect();
        let missed = release_files(
            &lane.spec,
            lane.from.as_ref(),
            shelf.dataset,
            &lacked,
            &lane.pool,
            &work,
        )
        .await?;
        failed.extend(
            missed
                .into_iter()
                .map(|(release, error)| (release, Err(format!("{error:#}")))),
        );
    }
    Ok(failed)
}

/// Receives `files` of `dataset` into Bronze, by way of the directory `work`, and returns what failed, by release.
///
/// # Errors
/// The store may not be written, the spool cannot be made, or the provider does not let the collector in.
pub async fn release_files(
    spec: &Spec,
    from: &dyn Catalogue,
    dataset: &Dataset,
    files: &[Listed],
    pool: &PgPool,
    work: &Path,
) -> anyhow::Result<Vec<(String, anyhow::Error)>> {
    let ledger = PgBronzeIngestUnitOfWork::new(pool.clone());
    let storage = live_write_bronze_object_storage_from_env().await?;
    let streaming = live_write_bronze_streaming_object_storage_from_env().await?;
    let spool = Spool {
        dir: SpoolDir::open(&work.join("spool"))?,
        storage: streaming.as_ref(),
    };
    let seen = Seen::load(pool, &spec.bronze_source(dataset)?).await?;
    let mut out = Bronze::new(spec, dataset, seen, &ledger, storage.as_ref(), Utc::now());
    receive(files, from, &spool, &mut out).await
}

/// Measures the ZIPs of `sources` not measured yet.
///
/// # Errors
/// The ledger or the store is out of reach. A ZIP that cannot be read is counted, and the next run reads it again.
pub async fn measured(sources: &BTreeSet<String>) -> anyhow::Result<JsonValue> {
    let members = RunConfig::for_sources(sources.iter().map(String::as_str))?;
    // The measurement records members.concurrency objects at a time.
    let pool =
        ledger_pool::connect_concurrent(&settings::required("DATABASE_URL")?, members.concurrency)
            .await?;
    let storage = R2ObjectStorage::from_env()
        .context("cannot configure the lakehouse for the member measurement")?;
    let summary = bronze_object_members::run_with(&pool, Arc::new(storage), &members).await?;
    Ok(
        json!({"selected": summary.selected, "zip": summary.zip, "members": summary.members, "failed": summary.failed}),
    )
}

#[cfg(test)]
mod tests;
