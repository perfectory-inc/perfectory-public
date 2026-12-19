//! `collect-vworld-parcel-edition`: the cadastral parcel edition collector of the AWS lane
//! `vworld_parcel_edition` (root ADR-0148; ADR-0616 §7 overlap; W101c 2026-12-02).
//!
//! One run is what the host's collection script did (an AWS-only job since 2026-12-02), and one step more:
//!
//! 1. List the provider's parcel dataset (`plan-vworld-dataset-collection` and
//!    `inventory-vworld-dataset-files` over the endpoint catalog cut to that one dataset) and take
//!    its newest base month.
//! 2. When the contract (with its accepted editions) holds that edition, stop: `unchanged`. A held
//!    edition's files the provider updated since are named; an accepted edition that is not
//!    served is collected again, as the host's job collects again an unserved edition.
//! 3. Otherwise collect the edition's directly downloadable files into Bronze
//!    (`ingest-vworld-dataset-files`, content-addressed keys), read each ZIP's central directory
//!    by ranged request (`bronze_object_members::measure`) and propose the contract entry.
//! 4. Accept it when it passes the contract's rule (`vworld_parcel_editions::propose`): one
//!    create-only object under `accepted_editions.prefix`, which every reader lays after the
//!    contract's editions. No pull request: the host's job stops here with exit 3 and a notice.
//!
//! The three provider steps stay their own commands and run as this binary's subprocesses, as the
//! host's job runs them (`FOUNDATION_PLATFORM_OUTBOX_PUBLISHER_EXE` names another binary): their
//! settings are their environment, and the V-World login is the lane's source key. A provider that
//! refuses the account ends the ingest with 77 (root ADR-0363); the run then says it waits for the
//! owner. Without `..._LIVE_WRITE=1` a run lists and says what it would collect, and collects
//! nothing.

use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context};
use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use foundation_outbox::object_storage::{
    ObjectWriteMode, PutObjectRequest, R2InventoryRequest, R2ObjectStorage, R2ObjectStorageConfig,
};
use foundation_outbox::{ObjectStorageService, PublishError};
use foundation_publisher_collection::bronze_object_members::{self, ObjectRanges};
use foundation_publisher_core::pipes::{EditionLag, Findings};
use foundation_publisher_silver::vworld_parcel_editions::{
    accepted_object, accepted_prefix, endpoint_catalog, held_reuploads, inventory_summary_csv,
    names, propose, provider_edition, select_inventory, with_accepted, Measured, CONTRACT_JSON,
};
use foundation_shared_kernel::settings;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

const PREFIX: &str = "FOUNDATION_PLATFORM_VWORLD_PARCEL_EDITION";
/// The exit status of an ingest whose provider refused the account (root ADR-0363).
pub(crate) const ACCOUNT_REFUSED: i32 = 77;
/// The line the run's summary starts with.
const SUMMARY: &str = "vworld-parcel-edition-json";
const DATASET: &str = "FOUNDATION_PLATFORM_VWORLD_DATASET";

/// What the provider steps gave back.
#[derive(Debug)]
pub(crate) enum Ingested {
    /// The ingest's evidence report.
    Evidence(Value),
    /// The provider refused the account; the owner acts.
    AccountRefused,
}

/// The provider steps that stay their own commands.
#[async_trait]
pub(crate) trait Provider: Send + Sync {
    /// The provider's file inventory of the parcel dataset, from the cut catalog and its summary.
    async fn inventory(&self, catalog: &Value, summary_csv: &str) -> anyhow::Result<Value>;
    /// Collects the files of `inventory` into Bronze.
    async fn ingest(&self, inventory: &Value) -> anyhow::Result<Ingested>;
}

/// The lakehouse side: the accepted editions, the collected objects' sizes and ranges, and the
/// create-only write of an acceptance.
#[async_trait]
pub(crate) trait Lake: Send + Sync {
    /// Every accepted-edition object under `prefix`.
    async fn accepted(&self, prefix: &str) -> anyhow::Result<Vec<Value>>;
    /// The size of object `key`.
    async fn size(&self, key: &str) -> anyhow::Result<u64>;
    /// Writes `body` at `key` unless an object is there; whether it wrote.
    async fn accept(&self, key: &str, body: &Value) -> anyhow::Result<bool>;
    /// Ranged reads of the collected objects.
    fn ranges(&self) -> &dyn ObjectRanges;
}

/// What a run did.
#[derive(Debug)]
pub(crate) struct Outcome {
    word: &'static str,
    summary: Value,
}

impl Outcome {
    fn new(word: &'static str, summary: Value) -> Self {
        Self { word, summary }
    }

    pub(crate) const fn word(&self) -> &'static str {
        self.word
    }

    pub(crate) fn summary_line(&self) -> String {
        format!("{SUMMARY} {}", self.summary)
    }
}

/// `collect-vworld-parcel-edition`.
///
/// # Errors
/// A provider step fails, a collected object cannot be measured, the proposal fails the
/// contract's rule, or the lakehouse refuses a read or the acceptance.
pub async fn run() -> anyhow::Result<()> {
    let work = PathBuf::from(settings::required(&format!("{PREFIX}_OUTPUT_DIR"))?);
    std::fs::create_dir_all(&work)
        .with_context(|| format!("failed to create {}", work.display()))?;
    let live_write = matches!(
        settings::one(&format!("{PREFIX}_LIVE_WRITE"))?
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref(),
        Some("1" | "true" | "yes")
    );
    let storage = R2ObjectStorage::from_env()
        .context("failed to configure the lakehouse for the V-World parcel edition collection")?;
    let provider = Subcommands::new(work)?;
    let contract: Value = serde_json::from_str(CONTRACT_JSON)?;
    // The endpoint catalog, which the plan reads cut to the parcel dataset: the release's file (the
    // lane's platform_files), as the host's job passes it, so the binary does not compile it in.
    let catalog_path = settings::required(&format!("{PREFIX}_ENDPOINT_CATALOG"))?;
    let catalog: Value = serde_json::from_str(
        &std::fs::read_to_string(&catalog_path)
            .with_context(|| format!("failed to read the endpoint catalog {catalog_path}"))?,
    )
    .with_context(|| format!("{catalog_path} is not JSON"))?;
    let lake = R2Lake { storage };
    let outcome = cycle(
        &contract,
        &catalog,
        &provider,
        &lake,
        live_write,
        Utc::now(),
    )
    .await?;
    println!("{}", outcome.summary_line());
    foundation_publisher_core::pipes::outcome(outcome.word(), Some(&outcome.summary));
    Ok(())
}

/// One run over its two seams.
///
/// # Errors
/// As [`run`].
pub(crate) async fn cycle(
    base: &Value,
    catalog: &Value,
    provider: &dyn Provider,
    lake: &dyn Lake,
    live_write: bool,
    now: DateTime<Utc>,
) -> anyhow::Result<Outcome> {
    let prefix = accepted_prefix(base)?;
    let contract = with_accepted(base, &lake.accepted(&prefix).await?)?;
    let cut = endpoint_catalog(catalog)?;
    let inventory = provider
        .inventory(&cut, &inventory_summary_csv(&contract, catalog)?)
        .await?;
    let (edition, held) = provider_edition(&contract, &inventory)?;
    let findings = serde_json::to_value(Findings {
        edition_lag: Some(edition_lag(&contract, now)?),
        ..Findings::default()
    })?;
    let mut summary = json!({"provider_edition": edition, "held": held,
        "editions": names(&contract)?, "served": contract["served_edition"], "findings": findings});
    if held {
        let reuploads = held_reuploads(&contract, &inventory, &edition)?;
        extend(&mut summary, json!({"reuploads": reuploads}));
        // An accepted edition that nobody serves is collected again when the provider re-uploaded
        // it; an edition of the contract file, or the served one, only warns (its entry is moved
        // by a reviewed change or a promotion).
        let accepted_only = base["editions"].get(&edition).is_none();
        if reuploads.is_empty() || !accepted_only || contract["served_edition"] == edition.as_str()
        {
            if !reuploads.is_empty() {
                tracing::warn!(edition = %edition, files = reuploads.len(), "the provider re-uploaded files of a held edition");
            }
            return Ok(Outcome::new("unchanged", summary));
        }
    }
    let (selected, files) = select_inventory(&inventory, &edition)?;
    extend(&mut summary, json!({"files": files}));
    if !live_write {
        extend(
            &mut summary,
            json!({"status": "dry run: nothing collected"}),
        );
        return Ok(Outcome::new("unchanged", summary));
    }
    let evidence = match provider.ingest(&selected).await? {
        Ingested::Evidence(evidence) => evidence,
        Ingested::AccountRefused => {
            extend(
                &mut summary,
                json!({"status": "waiting: the provider refused the account"}),
            );
            return Ok(Outcome::new(
                "waiting provider account action required",
                summary,
            ));
        }
    };
    let collected = collected(&evidence, files)?;
    let mut measured = Vec::with_capacity(collected.len());
    for (key, size) in collected {
        let size = match size {
            Some(size) => size,
            None => lake.size(&key).await?,
        };
        measured.push(measure(lake.ranges(), key, size).await?);
    }
    let entry = propose(&contract, &edition, &measured, now.date_naive())?;
    let at = now.to_rfc3339_opts(SecondsFormat::Secs, true);
    let (key, body) = accepted_object(&prefix, &edition, &entry, &at)?;
    let written = lake.accept(&key, &body).await?;
    extend(
        &mut summary,
        json!({"status": "accepted", "accepted_object": key, "written": written,
        "granularity_counts": entry["granularity_counts"], "extracted_on": entry["extracted_on"]}),
    );
    Ok(Outcome::new(
        if written { "changed" } else { "unchanged" },
        summary,
    ))
}

/// The served edition against the newest one the contract and its accepted objects hold (root ADR-0490 §7), for the
/// `served_edition_current` check (orchestration/foundation_dagster/findings.py): the host's readiness job raised it as
/// `FoundationParcelServedEditionBehind` until the host retired (2026-12-17). The wait counts from the newest edition's
/// `extracted_on.latest`, the day the provider finished it; the bound is `readiness.max_served_lag_days`.
pub(crate) fn edition_lag(contract: &Value, now: DateTime<Utc>) -> anyhow::Result<EditionLag> {
    let served = contract["served_edition"]
        .as_str()
        .context("the contract names no served_edition")?;
    let newest = names(contract)?
        .into_iter()
        .max()
        .context("the contract holds no edition")?;
    let unserved_days = if newest.as_str() > served {
        let latest = contract["editions"][&newest]["extracted_on"]["latest"]
            .as_str()
            .with_context(|| format!("edition {newest} has no extracted_on.latest"))?;
        let finished = NaiveDate::parse_from_str(latest, "%Y-%m-%d").with_context(|| {
            format!("edition {newest}'s extracted_on.latest {latest:?} is not a date")
        })?;
        (now.date_naive() - finished).num_days().max(0)
    } else {
        0
    };
    let max_unserved_days = contract
        .pointer("/readiness/max_served_lag_days")
        .and_then(Value::as_i64)
        .context("the contract names no readiness.max_served_lag_days")?;
    Ok(EditionLag {
        served: served.to_owned(),
        newest,
        unserved_days,
        max_unserved_days,
    })
}

fn extend(summary: &mut Value, more: Value) {
    if let (Some(summary), Value::Object(more)) = (summary.as_object_mut(), more) {
        summary.extend(more);
    }
}

/// The collected objects of the ingest's evidence, `(key, size)`: every selected file, landed or
/// already held, or nothing is proposed.
fn collected(evidence: &Value, files: usize) -> anyhow::Result<Vec<(String, Option<u64>)>> {
    let items = evidence
        .get("files")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|item| {
            matches!(
                item.get("status").and_then(Value::as_str),
                Some("succeeded" | "skipped_existing")
            )
        })
        .map(|item| {
            let key = item
                .get("object_key")
                .and_then(Value::as_str)
                .filter(|key| !key.is_empty())
                .map(str::to_owned);
            (key, item.get("size_bytes").and_then(Value::as_u64))
        })
        .collect::<Vec<_>>();
    ensure!(
        items.len() == files && items.iter().all(|(key, _)| key.is_some()),
        "the ingest holds {} of the {files} files of the edition; nothing is proposed",
        items.len()
    );
    Ok(items
        .into_iter()
        .filter_map(|(key, size)| key.map(|key| (key, size)))
        .collect())
}

/// One object's members and their dates, from its ZIP central directory.
async fn measure(ranges: &dyn ObjectRanges, key: String, size: u64) -> anyhow::Result<Measured> {
    let (outcome, _) = bronze_object_members::measure(ranges, &key, size).await;
    let bronze_object_members::Outcome::Zip(members) = outcome else {
        bail!("{key} could not be read as a ZIP: {outcome:?}");
    };
    let mut dates = members
        .iter()
        .filter_map(|member| member.modified)
        .map(|modified| modified.format("%Y-%m-%d").to_string())
        .collect::<Vec<_>>();
    dates.sort();
    dates.dedup();
    let mut names = members
        .into_iter()
        .map(|member| member.name)
        .collect::<Vec<_>>();
    names.sort();
    Ok(Measured {
        object_key: key,
        bytes: size,
        members: names,
        member_dates: dates,
    })
}

/// The publisher binary the provider steps run as.
fn publisher_exe() -> anyhow::Result<PathBuf> {
    if let Some(path) =
        settings::one(foundation_shared_kernel::settings::names::OUTBOX_PUBLISHER_EXE)?
    {
        return Ok(PathBuf::from(path));
    }
    std::env::current_exe().context("failed to resolve the outbox publisher executable")
}

/// The provider steps as this binary's commands, their files under the run's directory (the
/// parcel number change lane runs them too, `vworld_parcel_number_change_collect`).
pub(crate) struct Subcommands {
    exe: PathBuf,
    work: PathBuf,
}

impl Subcommands {
    /// The steps of this binary (or `FOUNDATION_PLATFORM_OUTBOX_PUBLISHER_EXE`), under `work`.
    pub(crate) fn new(work: PathBuf) -> anyhow::Result<Self> {
        Ok(Self {
            exe: publisher_exe()?,
            work,
        })
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.work.join(name)
    }

    /// Runs `command` with `settings` beside the run's environment; its exit status.
    pub(crate) async fn step(
        &self,
        command: &str,
        settings: &[(&str, &Path)],
    ) -> anyhow::Result<i32> {
        let mut step = tokio::process::Command::new(&self.exe);
        step.arg(command);
        for (name, value) in settings {
            step.env(format!("{DATASET}_{name}"), value);
        }
        let status = step
            .status()
            .await
            .with_context(|| format!("failed to start {command}"))?;
        status
            .code()
            .with_context(|| format!("{command} was stopped by a signal"))
    }
}

fn write_json(path: &Path, value: &Value) -> anyhow::Result<()> {
    std::fs::write(path, serde_json::to_vec_pretty(value)?)
        .with_context(|| format!("failed to write {}", path.display()))
}

fn read_json(path: &Path) -> anyhow::Result<Value> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("{} is not JSON", path.display()))
}

#[async_trait]
impl Provider for Subcommands {
    async fn inventory(&self, catalog: &Value, summary_csv: &str) -> anyhow::Result<Value> {
        let (cut, summary) = (
            self.path("catalog.json"),
            self.path("inventory-summary.csv"),
        );
        let (plan, inventory) = (self.path("plan.json"), self.path("inventory.json"));
        write_json(&cut, catalog)?;
        std::fs::write(&summary, summary_csv)
            .with_context(|| format!("failed to write {}", summary.display()))?;
        let planned = self
            .step(
                "plan-vworld-dataset-collection",
                &[
                    ("ENDPOINT_CATALOG_PATH", &cut),
                    ("INVENTORY_SUMMARY_PATH", &summary),
                    ("COLLECTION_PLAN_PATH", &plan),
                ],
            )
            .await?;
        ensure!(
            planned == 0,
            "plan-vworld-dataset-collection exited {planned}"
        );
        let listed = self
            .step(
                "inventory-vworld-dataset-files",
                &[
                    ("COLLECTION_PLAN_PATH", &plan),
                    ("FILE_INVENTORY_PATH", &inventory),
                ],
            )
            .await?;
        ensure!(
            listed == 0,
            "inventory-vworld-dataset-files exited {listed}"
        );
        read_json(&inventory)
    }

    async fn ingest(&self, inventory: &Value) -> anyhow::Result<Ingested> {
        let (selected, evidence) = (
            self.path("inventory-edition.json"),
            self.path("ingest-evidence.json"),
        );
        let spool = self.path("spool");
        write_json(&selected, inventory)?;
        std::fs::create_dir_all(&spool)
            .with_context(|| format!("failed to create {}", spool.display()))?;
        let one = Path::new("1");
        // The provider reuses file numbers across editions, so the keys are the bytes (root ADR-0152).
        let content = Path::new("content_addressed");
        let status = self
            .step(
                "ingest-vworld-dataset-files",
                &[
                    ("FILE_INVENTORY_PATH", &selected),
                    ("FILE_INGEST_EVIDENCE_PATH", &evidence),
                    ("FILE_LIVE_WRITE", one),
                    ("FILE_CONFIRM_FULL_DOWNLOAD", one),
                    ("FILE_BRONZE_KEY", content),
                    ("FILE_SPOOL_DIR", &spool),
                ],
            )
            .await?;
        match status {
            0 => Ok(Ingested::Evidence(read_json(&evidence)?)),
            ACCOUNT_REFUSED => Ok(Ingested::AccountRefused),
            other => bail!("ingest-vworld-dataset-files exited {other}"),
        }
    }
}

/// The lakehouse through the lane's own keys.
struct R2Lake {
    storage: R2ObjectStorage,
}

/// The accepted-edition entries under `prefix` (`accepted_editions.prefix`), each the JSON object the
/// collector wrote: what every reader lays after the contract's editions (`with_accepted`).
///
/// # Errors
/// The prefix cannot be listed, or an entry cannot be read or is not JSON.
pub(crate) async fn accepted_editions(
    storage: &R2ObjectStorage,
    prefix: &str,
) -> anyhow::Result<Vec<Value>> {
    let listed = storage
        .inventory_audit(R2InventoryRequest::new(Some(prefix), None)?)
        .await?;
    let mut accepted = Vec::new();
    let ours = |key: &str| {
        Path::new(key)
            .extension()
            .is_some_and(|extension| extension == "json")
    };
    for object in listed.objects().iter().filter(|object| ours(&object.key)) {
        let bytes = storage.read_object_bytes(&object.key).await?;
        accepted.push(
            serde_json::from_slice(&bytes)
                .with_context(|| format!("{} is not JSON", object.key))?,
        );
    }
    Ok(accepted)
}

/// The parcel source contract as every reader reads it: the embedded contract with the editions the
/// collector accepted laid over it (`with_accepted`), read through the lakehouse reader pair. The
/// lineage derive and the pairing rules read their editions here (root ADR-0635), as the boundary
/// load does.
///
/// # Errors
/// The reader pair is not configured, the accepted editions cannot be read, or one is refused.
pub(crate) async fn source_contract_read() -> anyhow::Result<Value> {
    let storage = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("failed to configure the lakehouse reader for the accepted parcel editions")?,
    );
    let base: Value = serde_json::from_str(CONTRACT_JSON)?;
    with_accepted(
        &base,
        &accepted_editions(&storage, &accepted_prefix(&base)?).await?,
    )
}

#[async_trait]
impl Lake for R2Lake {
    async fn accepted(&self, prefix: &str) -> anyhow::Result<Vec<Value>> {
        accepted_editions(&self.storage, prefix).await
    }

    async fn size(&self, key: &str) -> anyhow::Result<u64> {
        let listed = self
            .storage
            .inventory_audit(R2InventoryRequest::new(Some(key), None)?)
            .await?;
        let found = listed
            .objects()
            .iter()
            .find(|object| object.key == key)
            .with_context(|| format!("the lakehouse holds no {key}"))?;
        Ok(u64::try_from(found.size_bytes)?)
    }

    async fn accept(&self, key: &str, body: &Value) -> anyhow::Result<bool> {
        let mut bytes = serde_json::to_vec_pretty(body)?;
        bytes.push(b'\n');
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        match self
            .storage
            .put_object(PutObjectRequest {
                key: key.to_owned(),
                body: bytes,
                content_type: "application/json".to_owned(),
                cache_control: "no-store, max-age=0".to_owned(),
                write_mode: ObjectWriteMode::CreateOnly,
                sha256: Some(sha256),
            })
            .await
        {
            Ok(()) => Ok(true),
            // The same upload accepted before (a second run of the same day): the object stands.
            Err(PublishError::ObjectAlreadyExists { .. }) => Ok(false),
            Err(error) => Err(error).with_context(|| format!("failed to write {key}")),
        }
    }

    fn ranges(&self) -> &dyn ObjectRanges {
        &self.storage
    }
}

#[cfg(test)]
mod tests;
