//! A lane whose files are its partitions, one a release: the plan says which releases Bronze lacks, and a run of
//! partitions receives exactly those.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context as _};
use async_trait::async_trait;
use chrono::Utc;
use collection_domain::CollectionError;
use foundation_outbox::{
    object_storage::{R2InventoryRequest, WorkStoreSettings},
    ObjectStorageService, R2ObjectStorage,
};
use foundation_publisher_core::{ledger_pool, pipes};
use foundation_shared_kernel::settings;
use futures_util::{stream, StreamExt as _};
use serde_json::{json, Value as JsonValue};
use sqlx::PgPool;

use crate::{
    bronze::Bronze,
    bronze_object_members,
    bronze_object_storage::{
        live_write_bronze_object_storage_from_env,
        live_write_bronze_streaming_object_storage_from_env,
    },
    content_spool::SpoolDir,
    mode::releases::{
        distinct, listed, newest_first, receive, within, Body, Catalogue, Listed, Spool,
    },
    received::objects_of,
    seen::Seen,
    sources,
    spec::{Dataset, Limits, Spec},
};

/// The settings of the engine's commands: `FOUNDATION_PLATFORM_COLLECT_<name>`.
const PREFIX: &str = "FOUNDATION_PLATFORM_COLLECT";
/// The status of a release the provider no longer lists: no run can receive it, so its partition is dropped (lanes.py).
const UNLISTED: &str = "unlisted";
/// The status of a release only the provider's own agent gives and has not brought yet: the run starts the agent's task
/// for it and asks again (task_lane.py).
const FOR_THE_AGENT: &str = "for_the_agent";

/// One listed file and the dataset that lists it.
#[derive(Clone, Copy)]
struct Named<'a> {
    dataset: &'a Dataset,
    file: &'a Listed,
}

/// The files a provider gives only through its own download agent, as that agent's task left them in the work store: one
/// object a release, under the lane's `AGENT_PREFIX`.
struct Brought {
    store: R2ObjectStorage,
    prefix: String,
    releases: BTreeSet<String>,
}

impl Brought {
    async fn from_env() -> anyhow::Result<Self> {
        let prefix = settings::required(&format!("{PREFIX}_AGENT_PREFIX"))?;
        let store = R2ObjectStorage::work_store(&WorkStoreSettings::from_env()?).await?;
        let releases = store
            .inventory_audit(R2InventoryRequest::new(Some(&prefix), None)?)
            .await?
            .objects()
            .iter()
            .filter_map(|object| object.key.strip_prefix(&prefix).map(str::to_owned))
            .collect();
        Ok(Self {
            store,
            prefix,
            releases,
        })
    }
}

#[async_trait]
impl Catalogue for Brought {
    /// It lists nothing of its own: the provider's list names what it holds.
    async fn list(&self, _dataset: &Dataset) -> anyhow::Result<(usize, Vec<Listed>)> {
        Ok((0, Vec::new()))
    }

    async fn open(&self, file: &Listed) -> anyhow::Result<Body> {
        let object = self
            .store
            .open_object(&format!("{}{}", self.prefix, file.release()))
            .await?;
        Ok(Body {
            name: file.name.clone(),
            content_type: object.content_type,
            bytes: object.bytes,
            stream: stream::try_unfold(object.body, |mut body| async move {
                body.try_next()
                    .await
                    .map(|chunk| chunk.map(|chunk| (chunk, body)))
                    .map_err(|error| {
                        CollectionError::Infrastructure(format!(
                            "the work store's object broke off: {error}"
                        ))
                    })
            })
            .boxed(),
        })
    }
}

/// One dataset with what its provider lists and what Bronze holds of it.
struct Shelf<'a> {
    dataset: &'a Dataset,
    files: Vec<Listed>,
    seen: Seen,
}

impl Shelf<'_> {
    fn lacks_an_agents_file(&self) -> bool {
        self.files
            .iter()
            .any(|file| file.by_agent && file.held(&self.seen).is_none())
    }

    /// Takes out the files Bronze lacks that only the provider's agent gives and that are not among the `brought`; returns
    /// their releases.
    fn set_aside(&mut self, brought: Option<&BTreeSet<String>>) -> Vec<String> {
        let mut aside = Vec::new();
        self.files.retain(|file| {
            let release = file.release();
            let here = !file.by_agent
                || file.held(&self.seen).is_some()
                || brought.is_some_and(|brought| brought.contains(&release));
            if !here {
                aside.push(release);
            }
            here
        });
        aside
    }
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

    /// What Bronze holds of `dataset`, with what an agent or a run that was cut short wrote down there alone.
    async fn held(
        &self,
        dataset: &Dataset,
        storage: &dyn ObjectStorageService,
    ) -> anyhow::Result<Seen> {
        let out = Bronze::open(&self.spec, dataset, None, storage, &self.pool, Utc::now());
        Ok(out.await?.seen)
    }

    async fn shelves<'a>(&'a self, datasets: Vec<&'a Dataset>) -> anyhow::Result<Vec<Shelf<'a>>> {
        let mut shelves = Vec::new();
        for dataset in datasets {
            shelves.push(Shelf {
                dataset,
                files: listed(self.from.as_ref(), dataset).await?,
                seen: Seen::read(&self.pool, &self.spec.bronze_source(dataset)?).await?,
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

/// `collect-files`: receives the releases `FOUNDATION_PLATFORM_COLLECT_FILE_IDS` names, from the provider or, those only
/// its own agent gives, from where that agent's task left them, and measures what is inside the new ZIPs. A release that
/// failed is in the report, not an error: the step fails the run.
///
/// # Errors
/// The settings are wrong, a list cannot be read, or the ledger or the store is out of reach.
pub async fn files() -> anyhow::Result<()> {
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
    let storage = live_write_bronze_object_storage_from_env().await?;
    let mut report: BTreeMap<String, JsonValue> = wanted
        .into_iter()
        .map(|release| (release, json!({"status": UNLISTED})))
        .collect();
    let brought = if shelves.iter().any(Shelf::lacks_an_agents_file) {
        Some(Brought::from_env().await?)
    } else {
        None
    };
    for shelf in &mut shelves {
        for release in shelf.set_aside(brought.as_ref().map(|brought| &brought.releases)) {
            report.insert(release, json!({"status": FOR_THE_AGENT}));
        }
    }
    shelves.retain(|shelf| !shelf.files.is_empty());
    let failed = received(&lane, &shelves, brought.as_ref()).await?;
    let mut sources = BTreeSet::new();
    for shelf in &shelves {
        let source = lane.spec.bronze_source(shelf.dataset)?;
        let seen = lane.held(shelf.dataset, storage.as_ref()).await?;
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
                    let why = failed
                        .get(&release)
                        .map_or("the release did not land", String::as_str);
                    json!({"status": "failed", "error": why})
                },
                |(sha256, (key, bytes))| {
                    let before = file.held(&shelf.seen).is_some();
                    json!({"status": if before { "skipped_existing" } else { "succeeded" }, "object_key": key,
                           "size_bytes": bytes, "checksum_sha256": sha256, "error": null})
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

/// Receives the files of `shelves` Bronze lacks, the agent's from `brought`, and returns why one did not land, by release.
async fn received(
    lane: &Lane,
    shelves: &[Shelf<'_>],
    brought: Option<&Brought>,
) -> anyhow::Result<BTreeMap<String, String>> {
    let work = PathBuf::from(settings::required(&format!("{PREFIX}_OUTPUT_DIR"))?);
    let mut failed = BTreeMap::new();
    for shelf in shelves {
        let (by_agent, direct): (Vec<Listed>, Vec<Listed>) = shelf
            .files
            .iter()
            .filter(|file| file.held(&shelf.seen).is_none())
            .cloned()
            .partition(|file| file.by_agent);
        let brought = brought.map(|brought| (brought as &dyn Catalogue, by_agent));
        for (from, lacked) in [(lane.from.as_ref(), direct)].into_iter().chain(brought) {
            let missed =
                release_files(&lane.spec, from, shelf.dataset, &lacked, &lane.pool, &work).await?;
            failed.extend(
                missed
                    .into_iter()
                    .map(|(release, error)| (release, format!("{error:#}"))),
            );
        }
    }
    Ok(failed)
}

/// Receives those of `files` of `dataset` that Bronze lacks, by way of the directory `work`, and returns what failed, by
/// release.
///
/// # Errors
/// The store may not be written, the spool cannot be made, or the provider does not let the collector in.
pub async fn release_files<'a>(
    spec: &Spec,
    from: &dyn Catalogue,
    dataset: &Dataset,
    files: impl IntoIterator<Item = &'a Listed>,
    pool: &PgPool,
    work: &Path,
) -> anyhow::Result<Vec<(String, anyhow::Error)>> {
    let storage = live_write_bronze_object_storage_from_env().await?;
    let streaming = live_write_bronze_streaming_object_storage_from_env().await?;
    let spool = Spool {
        dir: SpoolDir::open(&work.join("spool"))?,
        storage: streaming.as_ref(),
    };
    let mut out = Bronze::open(spec, dataset, None, storage.as_ref(), pool, Utc::now()).await?;
    let lacked: Vec<Listed> = files
        .into_iter()
        .filter(|file| file.held(&out.seen).is_none())
        .cloned()
        .collect();
    receive(&lacked, from, &spool, &mut out).await
}

/// Reads what is inside the ZIPs of `sources` nothing has read.
///
/// # Errors
/// The database or the store is out of reach. A ZIP that cannot be read is counted, and the next run reads it again.
pub async fn measured(sources: &BTreeSet<String>) -> anyhow::Result<JsonValue> {
    let url = settings::required("DATABASE_URL")?;
    let tables = ledger_pool::connect_concurrent(&url, bronze_object_members::CONCURRENCY).await?;
    let storage =
        R2ObjectStorage::from_env().context("cannot configure the lakehouse to read the ZIPs")?;
    Ok(json!(
        bronze_object_members::read_new(&tables, &storage, sources).await?
    ))
}

#[cfg(test)]
mod tests;
