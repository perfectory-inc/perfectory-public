//! The index lane's own search engine: one process on the run's loopback, from the engine image the data API's task
//! runs (`orchestration/deploy/Dockerfile.aws`), so the index is built apart from the engines that serve it and
//! reaches them as one snapshot file.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use foundation_outbox::object_storage::{names_index, PARCEL_COPY};
use meilisearch_sdk::client::Client;
use serde_json::json;
use tokio::process::{Child, Command};

use crate::{
    search_index_contract::index_contract,
    search_name_index_sync::{finished, search_key, settings_saying, ENGINE_IMAGE_ENV},
    search_said_names::SaidNames,
    search_serving_init::search_only_key,
};

/// The engine's program in the code location image.
const PROGRAM: &str = "meilisearch";
/// How long the engine may take to answer: it unpacks the last snapshot first.
const START_WITHIN: Duration = Duration::from_secs(120);

/// A running engine; it stops with this value.
pub struct OwnEngine {
    process: Child,
    snapshots: PathBuf,
}

impl OwnEngine {
    /// Starts the engine of `engine_image` in the empty directory `work` under `master_key`, on the snapshot at
    /// `import` when one is given, and returns it with its client.
    ///
    /// # Errors
    /// The engine does not start or answer, or the program is not the release `engine_image` names.
    pub async fn start(
        engine_image: &str,
        master_key: &str,
        work: &Path,
        import: Option<&Path>,
    ) -> anyhow::Result<(Self, Client)> {
        let snapshots = work.join("snapshots");
        std::fs::create_dir_all(&snapshots)?;
        // A free port, asked of the system: the run's task has no other server, a laptop may.
        let address = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
        let mut command = Command::new(PROGRAM);
        command
            .arg("--db-path")
            .arg(work.join("names"))
            .arg("--snapshot-dir")
            .arg(&snapshots)
            // Made at every start; its default is `dumps/` where the process stands, the image's own directory its user
            // may not write (run a551ec70, 2026-12-23).
            .arg("--dump-dir")
            .arg(work.join("dumps"))
            .args(["--http-addr", &address.to_string()])
            .args([
                "--env",
                "production",
                "--no-analytics",
                "--log-level",
                "WARN",
            ]);
        if let Some(snapshot) = import {
            command.arg("--import-snapshot").arg(snapshot);
        }
        let mut process = command
            // Not an argument: the process list shows those.
            .env("MEILI_MASTER_KEY", master_key)
            // It builds a snapshot in the temporary directory, so that is here too.
            .env("TMPDIR", work)
            // The run's stdout is its report's.
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("cannot start {PROGRAM}"))?;
        let client = Client::new(format!("http://{address}"), Some(master_key))?;
        let started = tokio::time::Instant::now();
        while !client.is_healthy().await {
            if let Some(status) = process.try_wait()? {
                bail!("{PROGRAM} stopped at its start: {status}");
            }
            ensure!(
                started.elapsed() < START_WITHIN,
                "{PROGRAM} did not answer within {START_WITHIN:?}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // An engine imports a snapshot of another release without a word: the file's name carries the release, and the
        // program is held to it here.
        let running = client.get_version().await?.pkg_version;
        ensure!(
            engine_image.ends_with(&format!(":v{running}")),
            "{PROGRAM} is {running}, not {engine_image}"
        );
        Ok((Self { process, snapshots }, client))
    }

    /// The snapshot the engine wrote last (its `snapshotCreation` task finished).
    ///
    /// # Errors
    /// The directory does not hold one snapshot.
    pub fn snapshot(&self) -> anyhow::Result<PathBuf> {
        let mut files = std::fs::read_dir(&self.snapshots)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()?;
        files.retain(|path| path.extension().is_some_and(|kind| kind == "snapshot"));
        ensure!(
            files.len() == 1,
            "the engine left {} snapshots",
            files.len()
        );
        files.pop().context("the engine left no snapshot")
    }

    /// Stops the engine.
    ///
    /// # Errors
    /// The process cannot be stopped.
    pub async fn stop(mut self) -> anyhow::Result<()> {
        self.process.kill().await.context("cannot stop the engine")
    }
}

/// `verify-search-engine`: the engine as the lane runs it, on one synthetic name in the index of no edition of the parcels
/// and in an edition's, by the image's own user with no network: filled with the contract's settings, left as a snapshot,
/// started again from it, and asked for both with the search-only key the snapshot carries. The image build runs it
/// (`scripts/deploy/image_checks.py`).
///
/// # Errors
/// Any step fails, or the engine started from the snapshot does not find the name in both.
pub async fn verify() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let engine_image = foundation_shared_kernel::settings::required(ENGINE_IMAGE_ENV)?;
    let master_key = "synthetic-master-key";
    let home = tempfile::tempdir()?;
    let (first, second) = (home.path().join("first"), home.path().join("second"));
    std::fs::create_dir_all(&first)?;
    std::fs::create_dir_all(&second)?;
    let (engine, client) = OwnEngine::start(&engine_image, master_key, &first, None).await?;
    let said = SaidNames::from([("나라남도".to_owned(), vec!["가상도".to_owned()])]);
    let settings = settings_saying(&contract, said);
    let name =
        json!({"id": "a", "kind": "region", "name": "가상동", "display_name": "가상도 가상동"});
    let indexes =
        [PARCEL_COPY, PARCEL_COPY.of_registry(31)].map(|copy| names_index(&contract.index, &copy));
    for index in &indexes {
        let index = client.index(index);
        let task = index.set_settings(&settings).await?;
        finished(&client, task, "the settings").await?;
        let task = index.add_or_replace(&[&name], Some("id")).await?;
        finished(&client, task, "a name").await?;
    }
    search_key(&client, &contract).await?;
    finished(&client, client.create_snapshot().await?, "the snapshot").await?;
    let snapshot = engine.snapshot()?;
    engine.stop().await?;
    let (engine, client) =
        OwnEngine::start(&engine_image, master_key, &second, Some(&snapshot)).await?;
    // As the data API asks: with the key its init works out, not the one this engine answered.
    let key = search_only_key(master_key, &contract.search_only_uid)?;
    let reader = Client::new(client.get_host(), Some(key))?;
    for index in &indexes {
        let found = reader
            .index(index)
            .search()
            // By a former name of the 시도 above it.
            .with_query("나라남도 가상동")
            .execute::<serde_json::Value>()
            .await?
            .hits
            .len();
        ensure!(
            found == 1,
            "the engine started from its snapshot found {found} names in {index}"
        );
    }
    engine.stop().await?;
    println!("search-engine {engine_image}: filled, left as a snapshot and started again from it");
    Ok(())
}
