//! The V-World dataset sweep as its AWS lane runs it (root ADR-0168, ADR-0172, ADR-0606; the host's daily source
//! sweep's V-World lane, moved by W123g, coordinator 2026-12-03 D1): two commands, whose provider releases are the
//! lane's Dagster partitions (root ADR-0623, 2026-12-03 W101e note), as the HUB lanes'
//! (`building_hub_bulk_collect`). With `FOUNDATION_PLATFORM_VWORLD_DATASET_SWEEP_DAILY_COLLECTION` naming the
//! catalog's daily collection (`source_sweep`, whose block holds the cap):
//!
//! - `collect-vworld-dataset-sweep`, the lane's run at its beat: the endpoints of the catalog whose
//!   `daily_collection` it is, listed (`plan-vworld-dataset-collection`, `inventory-vworld-dataset-files`),
//!   and the listed files Bronze does not hold, newest first up to the catalog's `vworld_max_new_bytes_per_run`
//!   (`files_bronze_lacks`): its outcome's summary lists their releases, which the step adds as partitions, and the
//!   RAON selection archives Bronze lacks (`task_files`, `vworld_raon_archives_collect::plan_archives`), which the
//!   step adds with the prefix of the lane's x86 task. Its summary also has, per source, what Bronze lacks of every
//!   listed file whatever the limits (`unfetched`: files, bytes, the oldest provider date and each file,
//!   `unfetched_by_source`),
//!   which the lane's Dagster check holds to the contract's bound (root ADR-0514 §3, the host's "listed but not in
//!   Bronze" page). Until the ledger holds the host's rows of the listed sources it
//!   collects it says it waits for their import (`ledger_pool::awaiting_import`): it listed, and it neither reads the
//!   ledger's objects nor plans a file.
//! - `collect-vworld-dataset-files`, the run of the partitions Dagster starts once they are added: the listing
//!   again, cut to the releases `..._FILE_IDS` names (comma separated), collected into Bronze by
//!   `ingest-vworld-dataset-files` (content-addressed keys, a release Bronze holds skipped), then the members of the
//!   collected sources' unmeasured ZIPs (`bronze_object_members::run_with`). Its outcome's summary has each named
//!   release's result (`files`: status, key, size, the ledger's checksum; a release the provider no longer lists
//!   failed) and the member measurement's (`measured`); the step records each release as its partition.
//!
//! The provider steps run as this binary's commands (`vworld_parcel_edition_collect::Subcommands`); the V-World
//! login is the lane's source key. A provider that refuses the account (exit 77, root ADR-0363) leaves the run
//! waiting for the owner. The RAON selection archives are this lane's too, one writer per source (root ADR-0170,
//! coordinator 2026-12-03 option B): their partitions run `collect-vworld-raon-archives` in the lane's x86 task, the
//! files run below with the batch of the vendor's agent as its collection ([`Ingest`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context};
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_collection::bronze_object_members::{self, RunConfig};
use foundation_publisher_collection::vworld_dataset_file_ingest::sweep_plan::unfetched_by_source;
use foundation_publisher_collection::vworld_dataset_file_ingest::{
    files_bronze_lacks, inventory_of_releases,
};
use foundation_publisher_core::{ledger_pool, pipes};
use serde_json::{json, Map, Value};
use sqlx::PgPool;

use crate::public_data_control_support::{optional_env_value, required_env_value};
use crate::vworld_parcel_edition_collect::{Subcommands, ACCOUNT_REFUSED};

/// The lane's environment prefix (the contract's `env_prefix`), its task's command's too.
pub(crate) const PREFIX: &str = "FOUNDATION_PLATFORM_VWORLD_DATASET_SWEEP";
const SUMMARY: &str = "vworld-dataset-sweep-json";
/// What a release the provider no longer lists reports.
const UNLISTED: &str = "the provider no longer lists the release";
/// The statuses of a release Bronze holds after the run.
const LANDED: &[&str] = &["succeeded", "skipped_existing"];

/// The lane's daily collection, its run directory and the endpoint catalog.
pub(crate) struct Sweep {
    pub(crate) collection: String,
    pub(crate) steps: Subcommands,
    catalog_path: PathBuf,
    pub(crate) catalog: Value,
}

impl Sweep {
    fn from_env() -> anyhow::Result<Self> {
        let collection = required_env_value(&format!("{PREFIX}_DAILY_COLLECTION"))?;
        let work = PathBuf::from(required_env_value(&format!("{PREFIX}_OUTPUT_DIR"))?);
        std::fs::create_dir_all(&work)
            .with_context(|| format!("failed to create {}", work.display()))?;
        let catalog_path =
            PathBuf::from(required_env_value(&format!("{PREFIX}_ENDPOINT_CATALOG"))?);
        let catalog = read_json(&catalog_path)?;
        Ok(Self {
            collection,
            steps: Subcommands::new(work)?,
            catalog_path,
            catalog,
        })
    }

    /// The sources of the collection's endpoints; refuses a collection no endpoint names.
    fn sources(&self) -> anyhow::Result<BTreeSet<String>> {
        let sources = job_sources(&self.catalog, &self.collection);
        if sources.is_empty() {
            bail!(
                "no vworld_dataset endpoint of the catalog has daily_collection {}",
                self.collection
            );
        }
        Ok(sources)
    }

    /// The catalog's cap of listed new bytes a plan takes (root ADR-0606).
    fn max_new_bytes(&self) -> anyhow::Result<u64> {
        self.catalog["daily_collections"][&self.collection]["vworld_max_new_bytes_per_run"]
            .as_u64()
            .with_context(|| {
                format!(
                    "the catalog's daily_collections.{} names no vworld_max_new_bytes_per_run",
                    self.collection
                )
            })
    }

    /// Lists the collection's endpoints' files; the inventory's path.
    async fn inventory(&self) -> anyhow::Result<PathBuf> {
        let (plan, inventory) = (
            self.steps.path("plan.json"),
            self.steps.path("inventory.json"),
        );
        let planned = self
            .steps
            .step(
                "plan-vworld-dataset-collection",
                &[
                    ("ENDPOINT_CATALOG_PATH", &self.catalog_path),
                    ("DAILY_COLLECTION", Path::new(&self.collection)),
                    ("COLLECTION_PLAN_PATH", &plan),
                ],
            )
            .await?;
        if planned != 0 {
            bail!("plan-vworld-dataset-collection exited {planned}");
        }
        if let Some(endpoints) = optional_env_value(&format!("{PREFIX}_FILE_ENDPOINTS"))? {
            // A files run lists only its files' endpoints, which their plan named (W123n: every RAON file's run listed
            // every endpoint, 108 s of its 270 s).
            let named = endpoints.split(',').map(str::trim).collect::<BTreeSet<_>>();
            let mut collection = read_json(&plan)?;
            keep_endpoints(&mut collection, &named);
            std::fs::write(&plan, serde_json::to_vec(&collection)?)
                .with_context(|| format!("failed to write {}", plan.display()))?;
        }
        let listed = self
            .steps
            .step(
                "inventory-vworld-dataset-files",
                &[
                    ("COLLECTION_PLAN_PATH", &plan),
                    ("FILE_INVENTORY_PATH", &inventory),
                ],
            )
            .await?;
        if listed != 0 {
            bail!("inventory-vworld-dataset-files exited {listed}");
        }
        Ok(inventory)
    }
}

/// Keeps the collection plan's jobs of the `named` endpoints, or all of them when it lists none of those (the catalog
/// moved on since the plan named them): a files run then lists what its plan run listed.
fn keep_endpoints(collection: &mut Value, named: &BTreeSet<&str>) {
    let Some(jobs) = collection["jobs"].as_array_mut() else {
        return;
    };
    let named_job = |job: &Value| {
        job["endpoint_slug"]
            .as_str()
            .is_some_and(|slug| named.contains(slug))
    };
    if jobs.iter().any(named_job) {
        jobs.retain(named_job);
        // The inventory holds a plan to its count (`job_count`).
        collection["job_count"] = json!(collection["jobs"].as_array().map_or(0, Vec::len));
    }
}

/// The listing endpoint of each of `releases`, grouped by endpoint, from the inventory that listed them: the files run
/// of a release lists only its endpoint (`..._FILE_ENDPOINTS`, `Sweep::inventory`).
fn release_endpoints(
    inventory: &Value,
    releases: &BTreeSet<&str>,
) -> BTreeMap<String, Vec<String>> {
    let mut endpoints = BTreeMap::<String, Vec<String>>::new();
    for job in inventory["jobs"].as_array().into_iter().flatten() {
        let Some(slug) = job["endpoint_slug"].as_str() else {
            continue;
        };
        for file in job["files"].as_array().into_iter().flatten() {
            let Ok(item) = serde_json::from_value(file.clone()) else {
                continue;
            };
            let release =
                foundation_publisher_collection::vworld_dataset_file_ingest::release_key(&item);
            if releases.contains(release.as_str()) {
                endpoints.entry(slug.to_owned()).or_default().push(release);
            }
        }
    }
    endpoints
}

/// The Bronze sources of the catalog's `vworld_dataset` endpoints whose `daily_collection` is `collection`.
fn job_sources(catalog: &Value, collection: &str) -> BTreeSet<String> {
    catalog["endpoints"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|endpoint| {
            endpoint["group"] == "vworld_dataset" && endpoint["daily_collection"] == collection
        })
        .filter_map(|endpoint| {
            endpoint["bronze"]["source_slug"]
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

/// The sources of the inventory's jobs that list a file this lane collects (not a RAON selection archive, root
/// ADR-0170): the ones whose host ledger rows the lane waits for. A dataset whose files are all archives has no row
/// the host's sweep wrote, so the lane does not wait for it; the archives of the other sources ride their wait.
fn collected_sources(inventory: &Value) -> BTreeSet<String> {
    inventory["jobs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|job| {
            job["files"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|file| file["download_kind"] != "selection_archive")
        })
        .filter_map(|job| job["source_slug"].as_str().map(str::to_owned))
        .collect()
}

pub(crate) fn read_json(path: &Path) -> anyhow::Result<Value> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("{} is not JSON", path.display()))
}

/// Says the run waits for `what` and ends it.
fn waiting(what: &str) {
    pipes::not_ready(what);
    pipes::outcome("waiting", None);
}

/// `collect-vworld-dataset-sweep`: the releases Bronze lacks, which the step adds as the lane's partitions.
///
/// # Errors
/// The collection or the catalog is not set, a provider step fails, or the ledger cannot be read.
pub async fn run() -> anyhow::Result<()> {
    let sweep = Sweep::from_env()?;
    sweep.sources()?;
    let inventory = sweep.inventory().await?;
    let database_url = required_env_value("DATABASE_URL")?;
    let pool = ledger_pool::connect(&database_url)
        .await
        .context("cannot connect to the Foundation database")?;
    let outstanding =
        ledger_pool::awaiting_import(&pool, &collected_sources(&read_json(&inventory)?)).await;
    pool.close().await;
    if let Some(outstanding) = outstanding? {
        waiting(&outstanding);
        return Ok(());
    }
    let lacked = files_bronze_lacks(&inventory, sweep.max_new_bytes()?, &database_url).await?;
    let archives =
        crate::vworld_raon_archives_collect::plan_archives(&sweep, &inventory, &database_url)
            .await?;
    let bytes = lacked
        .planned
        .iter()
        .map(|file| file.size_bytes)
        .sum::<u64>();
    let files = lacked
        .planned
        .iter()
        .map(|file| file.release.as_str())
        .collect::<Vec<_>>();
    let named = files
        .iter()
        .copied()
        .chain(archives.releases.iter().map(String::as_str))
        .collect::<BTreeSet<_>>();
    let endpoints = release_endpoints(&read_json(&inventory)?, &named);
    let unfetched = unfetched_by_source(&lacked.lacking, &archives.lacking);
    let unfetched_files = lacked.lacking.len() + archives.lacking.len();
    println!(
        "{SUMMARY} {}",
        json!({"collection": sweep.collection, "files": files.len(), "listed_bytes": bytes,
               "task_files": archives.releases.len(), "unfetched_files": unfetched_files,
               "status": "planned"})
    );
    pipes::outcome(
        "unchanged",
        Some(
            &json!({"collection": sweep.collection, "files": files, "task_files": archives.releases,
                     "endpoints": endpoints, "archives_by_source": archives.by_source, "unfetched": unfetched}),
        ),
    );
    Ok(())
}

/// The names in `raw`, a comma-separated list of releases.
fn release_ids(raw: &str) -> anyhow::Result<BTreeSet<String>> {
    let ids = raw
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    if ids.is_empty() {
        bail!("{PREFIX}_FILE_IDS names no release");
    }
    Ok(ids)
}

/// `(download_ds_id, file_no)` of each file of the cut inventory, to its release: the listing names one release
/// of a file number at a time.
pub(crate) fn releases_by_file(cut: &Value) -> BTreeMap<(String, String), String> {
    cut["jobs"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|job| job["files"].as_array().into_iter().flatten())
        .filter_map(|file| {
            let item = serde_json::from_value(file.clone()).ok()?;
            Some((
                (
                    file["download_ds_id"].as_str()?.to_owned(),
                    file["file_no"].as_str()?.to_owned(),
                ),
                foundation_publisher_collection::vworld_dataset_file_ingest::release_key(&item),
            ))
        })
        .collect()
}

/// Each named release's result from the ingest's evidence, with the ledger's checksum of each object; a release
/// the evidence does not report failed (`missing`); and the sources of the releases Bronze holds.
pub(crate) fn release_results(
    cut: &Value,
    evidence: &Value,
    checksums: &BTreeMap<String, String>,
    missing: &str,
) -> (Map<String, Value>, BTreeSet<String>) {
    let releases = releases_by_file(cut);
    let mut files = releases
        .values()
        .map(|release| {
            (
                release.clone(),
                json!({"status": "failed", "error": missing}),
            )
        })
        .collect::<Map<_, _>>();
    let mut sources = BTreeSet::new();
    for file in evidence["files"].as_array().into_iter().flatten() {
        let key = (
            file["download_ds_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            file["file_no"].as_str().unwrap_or_default().to_owned(),
        );
        let Some(release) = releases.get(&key) else {
            continue;
        };
        let status = file["status"].as_str().unwrap_or("failed");
        let landed = LANDED.contains(&status);
        if landed {
            if let Some(source) = file["source_slug"].as_str() {
                sources.insert(source.to_owned());
            }
        }
        let object_key = file["object_key"].as_str();
        files.insert(
            release.clone(),
            json!({
                "status": if landed { status } else { "failed" },
                "object_key": object_key,
                "size_bytes": file["size_bytes"],
                "checksum_sha256": object_key.and_then(|key| checksums.get(key)),
                "error": if landed { Value::Null } else { json!(file["error_message"].as_str().unwrap_or(status)) },
            }),
        );
    }
    (files, sources)
}

/// The ledger's checksum of each object the evidence names.
pub(crate) async fn ledger_checksums(
    pool: &PgPool,
    evidence: &Value,
) -> anyhow::Result<BTreeMap<String, String>> {
    let keys = evidence["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|file| file["object_key"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT object_key, checksum_sha256 FROM catalog.bronze_object WHERE object_key = ANY($1)",
    )
    .bind(&keys)
    .fetch_all(pool)
    .await
    .context("failed to read the collected objects' checksums")?;
    Ok(rows.into_iter().collect())
}

/// Collects the releases of the cut inventory `cut`: each one's result and the sources of those Bronze holds; `None`
/// when the provider refused the account.
async fn ingest_releases(
    sweep: &Sweep,
    cut: &Value,
    pool: &PgPool,
) -> anyhow::Result<Option<(Map<String, Value>, BTreeSet<String>)>> {
    let (selected, evidence_path, spool) = (
        sweep.steps.path("inventory-releases.json"),
        sweep.steps.path("ingest-evidence.json"),
        sweep.steps.path("spool"),
    );
    std::fs::write(&selected, serde_json::to_vec(cut)?)
        .with_context(|| format!("failed to write {}", selected.display()))?;
    std::fs::create_dir_all(&spool)
        .with_context(|| format!("failed to create {}", spool.display()))?;
    let one = Path::new("1");
    let status = sweep
        .steps
        .step(
            "ingest-vworld-dataset-files",
            &[
                ("FILE_INVENTORY_PATH", &selected),
                ("FILE_INGEST_EVIDENCE_PATH", &evidence_path),
                ("FILE_LIVE_WRITE", one),
                ("FILE_CONFIRM_FULL_DOWNLOAD", one),
                ("FILE_EXCLUDE_SELECTION_ARCHIVES", one),
                // The provider reuses file numbers across releases, so the keys are the bytes (root ADR-0152).
                ("FILE_BRONZE_KEY", Path::new("content_addressed")),
                ("FILE_SPOOL_DIR", &spool),
            ],
        )
        .await?;
    if status == ACCOUNT_REFUSED {
        return Ok(None);
    }
    // A run with a failed file exits non-zero after it wrote its evidence; without evidence it did not run.
    if !evidence_path.exists() {
        bail!("ingest-vworld-dataset-files exited {status} without evidence");
    }
    let evidence = read_json(&evidence_path)?;
    let checksums = ledger_checksums(pool, &evidence).await?;
    Ok(Some(release_results(
        cut,
        &evidence,
        &checksums,
        &format!("ingest-vworld-dataset-files exited {status} and did not report the release"),
    )))
}

/// How a files run collects its releases: the provider's download (`ingest-vworld-dataset-files`) or, for the RAON
/// selection archives in the lane's x86 task, the batch of the vendor's agent
/// (`vworld_raon_archives_collect::ingest_archives`).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Ingest {
    Download,
    Raon,
}

/// `collect-vworld-dataset-files`: the releases the run's partitions name, then the members of their sources' new
/// ZIPs.
///
/// # Errors
/// As [`run_files_with`].
pub async fn run_files() -> anyhow::Result<()> {
    run_files_with(Ingest::Download).await
}

/// A files run whose releases `ingest` collects.
///
/// # Errors
/// The collection, the catalog or the releases are not named, the run is not live, a provider step fails, or the ledger
/// or the lakehouse cannot be read. A release that failed is in the summary, not an error: the step fails the run.
pub(crate) async fn run_files_with(ingest: Ingest) -> anyhow::Result<()> {
    let sweep = Sweep::from_env()?;
    let wanted = release_ids(&required_env_value(&format!("{PREFIX}_FILE_IDS"))?)?;
    if optional_env_value(&format!("{PREFIX}_LIVE_WRITE"))?.as_deref() != Some("1") {
        bail!("{PREFIX}_LIVE_WRITE=1 is required: the files run collects");
    }
    let inventory = read_json(&sweep.inventory().await?)?;
    let (cut, unlisted) = inventory_of_releases(&inventory, &wanted)?;
    let mut files = unlisted
        .iter()
        .map(|release| {
            (
                release.clone(),
                json!({"status": "failed", "error": UNLISTED}),
            )
        })
        .collect::<Map<_, _>>();
    let database_url = required_env_value("DATABASE_URL")?;
    let pool = ledger_pool::connect(&database_url)
        .await
        .context("cannot connect to the Foundation database")?;
    let mut sources = BTreeSet::new();
    if cut["jobs"].as_array().is_some_and(|jobs| !jobs.is_empty()) {
        let collected = match ingest {
            Ingest::Download => ingest_releases(&sweep, &cut, &pool).await?,
            Ingest::Raon => {
                crate::vworld_raon_archives_collect::ingest_archives(
                    &sweep,
                    &cut,
                    &pool,
                    &database_url,
                )
                .await?
            }
        };
        let Some((reported, landed_sources)) = collected else {
            pool.close().await;
            waiting("the owner's V-World account action (root ADR-0363): the provider refused the login");
            return Ok(());
        };
        files.extend(reported);
        sources = landed_sources;
    }
    let landed = files
        .values()
        .filter(|file| file["status"] == "succeeded")
        .count();
    pool.close().await;
    let measured = if sources.is_empty() {
        None
    } else {
        let members = RunConfig::for_sources(sources.iter().map(String::as_str))?;
        // The member measurement records members.concurrency objects at a time.
        let pool = ledger_pool::connect_concurrent(&database_url, members.concurrency)
            .await
            .context("cannot connect to the Foundation database")?;
        let storage = R2ObjectStorage::from_env()
            .context("cannot configure the lakehouse for the member measurement")?;
        let summary = bronze_object_members::run_with(&pool, Arc::new(storage), &members).await;
        pool.close().await;
        let summary = summary?;
        Some(json!({"selected": summary.selected, "zip": summary.zip,
                    "members": summary.members, "failed": summary.failed}))
    };
    let failed = files
        .values()
        .filter(|file| file["status"] == "failed")
        .count();
    println!(
        "{SUMMARY} {}",
        json!({"collection": sweep.collection, "files": wanted.len(), "landed": landed, "failed": failed, "measured": measured})
    );
    pipes::outcome(
        if landed > 0 { "changed" } else { "unchanged" },
        Some(
            &json!({"collection": sweep.collection, "sources": sources, "files": files, "measured": measured}),
        ),
    );
    Ok(())
}

#[cfg(test)]
mod tests;
