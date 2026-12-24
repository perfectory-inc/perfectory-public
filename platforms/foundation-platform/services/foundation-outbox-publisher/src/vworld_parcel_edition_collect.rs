//! `collect-vworld-parcel-edition`: the cadastral parcel edition collector of the AWS lane
//! `vworld_parcel_edition`.
//!
//! One run is what the host's collection script did (an AWS-only job since 2026-12-02), and one step more:
//!
//! 1. List the provider's parcel dataset and take its newest base month.
//! 2. When the contract (with its accepted editions) holds that edition, stop: `unchanged`. A held
//!    edition's files the provider updated since are named; an accepted edition is collected again.
//! 3. Otherwise collect the edition's directly downloadable files into Bronze with the collection
//!    engine (`collect::lane::release_files`), read each ZIP's central directory by ranged request
//!    (`bronze_object_members::measure`) and propose the contract entry.
//! 4. Accept it when it passes the contract's rule (`vworld_parcel_editions::propose`): one
//!    create-only object under `accepted_editions.prefix`, which every reader lays after the
//!    contract's editions.
//!
//! A provider that refuses the account ends the run as one that waits for the owner. Without
//! `..._LIVE_WRITE=1` a run lists and says what it would collect, and collects nothing.

use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context};
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use collect::{
    bronze::{objects_of, Object},
    bronze_object_members::{self, ObjectRanges},
    lane::release_files,
    mode::releases::{Catalogue, Listed},
    run::{as_one, waits_for_the_owner},
    seen::Seen,
    sources,
    spec::{Dataset, Spec},
};
use foundation_outbox::object_storage::{
    ObjectWriteMode, PutObjectRequest, R2InventoryRequest, R2ObjectStorage, R2ObjectStorageConfig,
};
use foundation_outbox::{ObjectStorageService, PublishError};
use foundation_publisher_core::ledger_pool;
use foundation_publisher_silver::vworld_parcel_editions::{
    accepted_object, accepted_prefix, base_month, held_reuploads, names, propose, provider_edition,
    with_accepted, Measured, CONTRACT_JSON,
};
use foundation_shared_kernel::settings;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;

const PREFIX: &str = "FOUNDATION_PLATFORM_VWORLD_PARCEL_EDITION";
/// The line the run's summary starts with.
const SUMMARY: &str = "vworld-parcel-edition-json";
/// The parcel dataset in the source's `source.yaml`.
const DATASET: &str = "parcel";

/// The provider's parcel dataset.
#[async_trait]
pub(crate) trait Provider: Send + Sync {
    /// Every file the provider lists.
    async fn list(&self) -> anyhow::Result<Vec<Listed>>;
    /// Collects the files Bronze lacks of `files`, and returns the object of every one of them.
    async fn collect(&self, files: &[&Listed]) -> anyhow::Result<Vec<Object>>;
}

/// The lakehouse side: the accepted editions, the collected objects' ranges, and the create-only
/// write of an acceptance.
#[async_trait]
pub(crate) trait Lake: Send + Sync {
    /// Every accepted-edition object under `prefix`.
    async fn accepted(&self, prefix: &str) -> anyhow::Result<Vec<Value>>;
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
    let provider = Engine::new(work).await?;
    let contract: Value = serde_json::from_str(CONTRACT_JSON)?;
    let lake = R2Lake { storage };
    let outcome = match cycle(&contract, &provider, &lake, live_write, Utc::now()).await {
        Err(error) if waits_for_the_owner(&error) => return Ok(()),
        outcome => outcome?,
    };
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
    provider: &dyn Provider,
    lake: &dyn Lake,
    live_write: bool,
    now: DateTime<Utc>,
) -> anyhow::Result<Outcome> {
    let prefix = accepted_prefix(base)?;
    let contract = with_accepted(base, &lake.accepted(&prefix).await?)?;
    let listed = provider.list().await?;
    let (edition, held) =
        provider_edition(&contract, listed.iter().map(|file| file.edition.as_str()))?;
    let month = base_month(&edition);
    let of_edition = || listed.iter().filter(|file| file.edition.trim() == month);
    let mut summary = json!({"provider_edition": edition, "held": held,
        "editions": names(&contract)?});
    if held {
        let days = of_edition().filter_map(|file| Some((file.name.as_str(), file.uploaded?)));
        let reuploads = held_reuploads(&contract, days, &edition)?;
        extend(&mut summary, json!({"reuploads": reuploads}));
        // An accepted edition is collected again when the provider re-uploaded it; an edition of the
        // contract file only warns (its entry is moved by a reviewed change).
        let accepted_only = base["editions"].get(&edition).is_none();
        if reuploads.is_empty() || !accepted_only {
            if !reuploads.is_empty() {
                tracing::warn!(edition = %edition, files = reuploads.len(), "the provider re-uploaded files of a held edition");
            }
            return Ok(Outcome::new("unchanged", summary));
        }
    }
    // The files the provider serves only through its download agent are left out; every other file of the edition must
    // be collected, or nothing is proposed.
    let files: Vec<&Listed> = of_edition().filter(|file| !file.by_agent).collect();
    ensure!(
        !files.is_empty(),
        "the provider lists no file of edition {edition}"
    );
    extend(&mut summary, json!({"files": files.len()}));
    if !live_write {
        extend(
            &mut summary,
            json!({"status": "dry run: nothing collected"}),
        );
        return Ok(Outcome::new("unchanged", summary));
    }
    let collected = provider.collect(&files).await?;
    let mut measured = Vec::with_capacity(collected.len());
    for object in collected {
        measured.push(measure(lake.ranges(), object.key, object.bytes).await?);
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

fn extend(summary: &mut Value, more: Value) {
    if let (Some(summary), Value::Object(more)) = (summary.as_object_mut(), more) {
        summary.extend(more);
    }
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

/// The parcel dataset through the collection engine.
struct Engine {
    spec: Spec,
    from: Box<dyn Catalogue>,
    pool: PgPool,
    work: PathBuf,
}

impl Engine {
    async fn new(work: PathBuf) -> anyhow::Result<Self> {
        let (spec, make) = sources::named("vworld-dataset")?;
        let from = make.catalogue(&spec)?;
        let pool = ledger_pool::connect(&settings::required("DATABASE_URL")?).await?;
        Ok(Self {
            spec,
            from,
            pool,
            work,
        })
    }

    fn dataset(&self) -> anyhow::Result<&Dataset> {
        self.spec
            .datasets
            .get(DATASET)
            .with_context(|| format!("source.yaml has no dataset {DATASET}"))
    }
}

#[async_trait]
impl Provider for Engine {
    async fn list(&self) -> anyhow::Result<Vec<Listed>> {
        let dataset = self.dataset()?;
        self.from.list(dataset).await
    }

    async fn collect(&self, files: &[&Listed]) -> anyhow::Result<Vec<Object>> {
        let dataset = self.dataset()?;
        let source = self.spec.bronze_source(dataset)?;
        let seen = Seen::load(&self.pool, &source).await?;
        let lacked: Vec<Listed> = files
            .iter()
            .filter(|file| file.held(&seen).is_none())
            .map(|file| (*file).clone())
            .collect();
        let failed = release_files(
            &self.spec,
            self.from.as_ref(),
            dataset,
            &lacked,
            &self.pool,
            &self.work,
        )
        .await?;
        if let Some(error) = as_one(failed) {
            return Err(error.context("the edition is not whole; nothing is proposed"));
        }
        let seen = Seen::load(&self.pool, &source).await?;
        let held = files
            .iter()
            .map(|file| {
                file.held(&seen)
                    .with_context(|| format!("Bronze holds no {}", file.release()))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let objects = objects_of(&self.pool, &source, held.iter().copied()).await?;
        held.into_iter()
            .map(|sha256| {
                objects
                    .get(sha256)
                    .cloned()
                    .with_context(|| format!("the ledger holds no object of {sha256}"))
            })
            .collect()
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
/// lineage derive and the pairing rules read their editions here, as the boundary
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
