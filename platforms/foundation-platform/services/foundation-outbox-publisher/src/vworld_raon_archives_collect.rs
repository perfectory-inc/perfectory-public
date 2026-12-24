//! `collect-vworld-raon-archives`: the V-World files over about 500 MB, which the provider gives only through its RAON
//! agent.
//!
//! They are the V-World sweep lane's, one writer a source: its plan (`collect-plan`) says which archives Bronze lacks and
//! holds one run to its count, and the lane's x86 task (`config/aws-platform.contract.json`
//! `collect.lanes.vworld_dataset_sweep.files.task`; the vendor's agent is amd64 only) receives the partitions it is
//! given through [`Raon`]: the worker's batch (`..._BATCH_ENTRYPOINT`) drives the vendor's agent, which runs in a
//! container of its own (`files.task.agent`), and each file it receives lands content-addressed through this binary's
//! `import-provider-acquisition-landing`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Context;
use async_trait::async_trait;
use collect::lane::{Agent, Named, Received};
use foundation_shared_kernel::settings;
use serde_json::{json, Value};

/// The settings of the engine's commands.
const PREFIX: &str = "FOUNDATION_PLATFORM_COLLECT";

/// The jobs of `files`, as the worker reads them (`raon_batch.load_selection`).
fn selection(files: &[Named<'_>]) -> anyhow::Result<Value> {
    let jobs = files
        .iter()
        .map(|named| {
            let (dataset, number) = named
                .file
                .id
                .split_once('-')
                .with_context(|| format!("{} is no file number of V-World", named.file.id))?;
            let edition = named.file.edition.trim();
            Ok(json!({
                "source_slug": named.spec.bronze_source(named.dataset)?,
                "operation": named.dataset.operation(),
                "source_name": named.dataset.name_ko,
                "dataset_name": named.dataset.slug,
                "download_ds_id": dataset,
                "file_no": number,
                "provider_file_id": named.file.id,
                "provider_file_name": named.file.name,
                // The listing writes `-` or nothing where it has no value.
                "base_ym": (!matches!(edition, "" | "-")).then_some(edition),
                "updated_at": named.file.uploaded,
            }))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(json!({ "jobs": jobs }))
}

/// What the batch did with each of `files`, from its exit status and its summary: a file it committed landed, any other
/// did not.
fn outcomes(files: &[Named<'_>], exit: i32, batch: Option<&Value>) -> Received {
    let results = batch
        .and_then(|batch| batch["results"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|result| Some((result["provider_file_id"].as_str()?, result)))
        .collect::<BTreeMap<_, _>>();
    files
        .iter()
        .map(|named| {
            let outcome = match (batch, results.get(named.file.id.as_str())) {
                (_, Some(result)) => {
                    match (&result["status"], result["checksum_sha256"].as_str()) {
                        (status, Some(sha256)) if status == "committed" => Ok(sha256.to_owned()),
                        (status, _) => Err(result["error_kind"]
                            .as_str()
                            .or_else(|| status.as_str())
                            .unwrap_or("failed")
                            .to_owned()),
                    }
                }
                (Some(_), None) => Err("the RAON batch did not report it".to_owned()),
                (None, None) => Err(format!("the RAON batch exited {exit} and wrote no summary")),
            };
            (named.file.release(), outcome)
        })
        .collect()
}

/// The names of this command's environment the worker's batch reads, the only ones it passes on:
/// `raon-batch-entrypoint.sh`'s options, the image's and Python's, `raon_batch.py`'s V-World login (the naming contract's
/// names) and requests, and the Bronze write and ledger of the `import-provider-acquisition-landing` it runs per file,
/// whose writer pair renews through `..._CREDENTIAL_PROCESS`: the lane's vend alias asked as the task's role (ECS's
/// container credentials). Not the lane's reader pair, its own settings, Dagster's or the Pipes session's: only this
/// command reports to the run, and a child's outcome line would end its session. The vendor's agent gets none of these:
/// it runs in a container of its own, under `env -i` (`raon-agent-entrypoint.sh`).
fn batch_environment_names() -> anyhow::Result<Vec<&'static str>> {
    use collect::vworld_credentials::{vworld_password_name, vworld_username_name};
    use foundation_publisher_core::runtime_environment::{
        EXECUTION_CONTEXT_ENV, RUNTIME_ENVIRONMENT_ENV,
    };
    let mut names = vec![
        "PATH",
        "HOME",
        "LANG",
        "LC_ALL",
        "TZ",
        "PYTHONUNBUFFERED",
        "PLAYWRIGHT_BROWSERS_PATH",
        "DISPLAY",
        "RAON_AGENT_BOOT_TIMEOUT_SECONDS",
        vworld_username_name()?,
        vworld_password_name()?,
        foundation_shared_kernel::settings::names::VWORLD_DATASET_COOKIE_HEADER,
        foundation_shared_kernel::settings::names::VWORLD_USER_AGENT,
        foundation_shared_kernel::settings::names::VWORLD_DATASET_FILE_USER_AGENT,
        RUNTIME_ENVIRONMENT_ENV,
        EXECUTION_CONTEXT_ENV,
        foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_STAGING_DIR,
        foundation_shared_kernel::settings::names::BRONZE_OBJECT_STORAGE_DRIVER,
        foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ACCOUNT_ID,
        foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ENDPOINT,
        foundation_shared_kernel::settings::names::R2_LAKEHOUSE_BUCKET,
        foundation_shared_kernel::settings::names::R2_LAKEHOUSE_REGION,
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_ACCESS_KEY_ID,
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SECRET_ACCESS_KEY,
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SESSION_TOKEN,
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_CREDENTIAL_PROCESS,
        "DATABASE_URL",
        "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
        "AWS_REGION",
        "AWS_DEFAULT_REGION",
    ];
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

/// Of `parent`, the variables the worker's batch gets: those `batch_environment_names` names.
fn batch_environment(
    parent: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> anyhow::Result<Vec<(std::ffi::OsString, std::ffi::OsString)>> {
    let names = batch_environment_names()?;
    Ok(parent
        .into_iter()
        .filter(|(name, _)| name.to_str().is_some_and(|name| names.contains(&name)))
        .collect())
}

/// Runs the worker's batch on `plan`, its files staged under `output_root`, in an environment of only
/// [`batch_environment`]'s variables; its exit status.
async fn run_batch(
    entrypoint: &Path,
    plan: &Path,
    output_root: &Path,
    batch_id: &str,
) -> anyhow::Result<i32> {
    let mut batch = tokio::process::Command::new(entrypoint);
    batch
        .env_clear()
        .envs(batch_environment(
            batch_environment_names()?
                .into_iter()
                .filter_map(|name| Some((name.into(), settings::one(name).ok()??.into()))),
        )?)
        .env("BATCH_ID", batch_id)
        .env("PROVIDER_ACQUISITION_SELECTION_JSON", plan)
        .env("PROVIDER_ACQUISITION_OUTPUT_ROOT", output_root);
    let status = batch
        .status()
        .await
        .with_context(|| format!("failed to start the RAON batch {}", entrypoint.display()))?;
    status
        .code()
        .context("the RAON batch was stopped by a signal")
}

/// The worker's batch as the lane's download agent.
struct Raon {
    entrypoint: PathBuf,
    work: PathBuf,
}

#[async_trait]
impl Agent for Raon {
    async fn receive(&self, files: &[Named<'_>]) -> anyhow::Result<Received> {
        let (plan, output_root) = (self.work.join("raon-plan.json"), self.work.join("batch"));
        std::fs::create_dir_all(&output_root)
            .with_context(|| format!("failed to create {}", output_root.display()))?;
        std::fs::write(&plan, serde_json::to_vec(&selection(files)?)?)
            .with_context(|| format!("failed to write {}", plan.display()))?;
        let batch_id = format!("raon-{}", chrono::Utc::now().format("%Y%m%dT%H%M%SZ"));
        let exit = run_batch(&self.entrypoint, &plan, &output_root, &batch_id).await?;
        let summary = std::fs::read(output_root.join(&batch_id).join("summary.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Ok(outcomes(files, exit, summary.as_ref()))
    }
}

/// `collect-vworld-raon-archives`: the sweep's files run of the archives its partitions name.
///
/// # Errors
/// As the sweep's files run, or the batch cannot be started.
pub async fn run() -> anyhow::Result<()> {
    collect::lane::files(Some(&Raon {
        entrypoint: settings::required(&format!("{PREFIX}_BATCH_ENTRYPOINT"))?.into(),
        work: settings::required(&format!("{PREFIX}_OUTPUT_DIR"))?.into(),
    }))
    .await
}

#[cfg(test)]
mod tests;
