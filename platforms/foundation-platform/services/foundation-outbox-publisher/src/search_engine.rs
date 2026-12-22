//! The index lane's own search engine: one process on the run's loopback, from the engine image the data API's task
//! runs (`orchestration/deploy/Dockerfile.aws`), so the index is built apart from the engines that serve it and
//! reaches them as one snapshot file.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{bail, ensure, Context};
use meilisearch_sdk::client::Client;
use tokio::process::{Child, Command};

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
