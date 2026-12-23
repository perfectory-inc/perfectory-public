//! The registry copy the service answers from, and the newer one it takes while it runs.
//!
//! The init container leaves the first copy and its record on the shared volume. From then on the service asks the
//! work store for the record now and then ([`follow`]) and, when it names another copy, takes it beside the first,
//! opens it, and puts it in the old one's place. A request holds the copy it began with, so a
//! query running at that moment ends on the copy it started on, and the old copy closes with its last request.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, RwLock},
    time::Duration,
};

use anyhow::Context as _;
use foundation_outbox::object_storage::{
    ServingFile, ServingFileStore, WorkStoreSettings, PARCEL_COPY,
};
use serde::{Deserialize, Serialize};
use tokio::{runtime::Handle, sync::OwnedSemaphorePermit, task::AbortHandle};

/// How often the work store's record is asked: the lane writes a copy a day at most.
const ASK_EVERY: Duration = Duration::from_secs(300);

/// What the service reads of a copy's record beside its file.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct About {
    parcels: usize,
}

/// The copy in service, shared by every request.
#[derive(Clone, Default)]
pub struct Copy(Arc<RwLock<Option<Arc<Opened>>>>);

/// One opened copy.
pub struct Opened(Mutex<duckdb::Connection>);

impl Opened {
    /// A connection of the caller's own: `DuckDB` runs the reads of several connections at once, those of one in turn.
    /// The lock is held for the clone alone, as the driver's own pool does (duckdb `r2d2.rs`), so no read waits for
    /// another's query.
    pub fn connect(&self) -> anyhow::Result<duckdb::Connection> {
        let connection = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_clone()?;
        // `USE` is the connection's, `ATTACH` the engine's.
        connection.execute_batch("USE registry;")?;
        Ok(connection)
    }

    /// Runs `read` on a connection of its own off the request thread, holding `turn` until it has really ended. The
    /// read ends with its asker: dropping this future (the router's time limit, a closed connection) stops it.
    pub async fn read<T: Send + 'static>(
        &self,
        turn: OwnedSemaphorePermit,
        read: impl FnOnce(&duckdb::Connection) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let connection = self.connect()?;
        let query = connection.interrupt_handle();
        let task = tokio::task::spawn_blocking(move || {
            let _held = turn;
            read(&connection)
        });
        let _stop = StopWithAsker {
            running: task.abort_handle(),
            query,
        };
        task.await?
    }
}

/// Interrupts a read still running when its asker has gone.
struct StopWithAsker {
    running: AbortHandle,
    query: Arc<duckdb::InterruptHandle>,
}

impl Drop for StopWithAsker {
    fn drop(&mut self) {
        let Ok(runtime) = Handle::try_current() else {
            return;
        };
        if self.running.is_finished() {
            return;
        }
        tracing::warn!("a read of the copy was stopped: its asker no longer waits");
        let (running, query) = (self.running.clone(), Arc::clone(&self.query));
        runtime.spawn(async move {
            // Until it ends: an interrupt that falls between two of its statements stops neither.
            while !running.is_finished() {
                query.interrupt();
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
    }
}

impl Copy {
    /// The copy a request reads, to its end.
    pub fn now(&self) -> Option<Arc<Opened>> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Opens the copy at `path` and serves it from the next request on; the one in service stays when it does not
    /// open or lacks one of `tables`.
    pub fn serve(&self, path: &Path, tables: &[&str]) -> anyhow::Result<()> {
        // Read-only through DuckDB's ATTACH: the engine keeps its own memory and thread defaults,
        // which only duckdb_parquet_stage::open_engine may change (tools/semgrep/rules/duckdb-settings.yml).
        // An engine of its own for each copy, not ATTACH OR REPLACE in one: DuckDB does not document what that does
        // to a query running on the copy replaced.
        let connection = duckdb::Connection::open_in_memory()?;
        connection
            .execute_batch(&format!(
                "ATTACH '{}' AS registry (READ_ONLY);",
                path.display().to_string().replace('\'', "''")
            ))
            .with_context(|| format!("failed to open the parcel copy {}", path.display()))?;
        let opened = Opened(Mutex::new(connection));
        let connection = opened.connect()?;
        for table in tables {
            connection
                .execute_batch(&format!("SELECT * FROM {table} LIMIT 1;"))
                .with_context(|| format!("the parcel copy {} has no {table}", path.display()))?;
        }
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(opened));
        Ok(())
    }
}

/// Where the service follows its copies.
#[derive(Clone, Debug)]
pub struct Source {
    pub store: WorkStoreSettings,
    pub prefix: String,
    pub scope: Vec<String>,
    /// The copy the init left; its record is beside it.
    pub first: PathBuf,
}

/// Takes each newer copy the store's record names, for as long as the service runs. A copy that cannot be taken or
/// opened is told and asked again; the one in service answers meanwhile.
pub async fn follow(copy: Copy, source: Source, tables: Vec<String>) {
    let mut served = first_key(&source.first);
    let mut held = source.first.clone();
    let mut asked = tokio::time::interval(ASK_EVERY);
    asked.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        asked.tick().await;
        match newer(&source, served.as_deref()).await {
            Ok(None) => {}
            Ok(Some((record, path))) => {
                let (serving, tables, opened) = (copy.clone(), tables.clone(), path.clone());
                let swapped = tokio::task::spawn_blocking(move || {
                    let tables: Vec<&str> = tables.iter().map(String::as_str).collect();
                    serving.serve(&opened, &tables)
                })
                .await
                .map_err(anyhow::Error::from)
                .and_then(std::convert::identity);
                let gone = match swapped {
                    Ok(()) => {
                        tracing::info!(copy = %record.key, parcels = record.about.parcels, "a newer copy is in service");
                        served = Some(record.key);
                        std::mem::replace(&mut held, path)
                    }
                    Err(error) => {
                        tracing::error!(copy = %record.key, error = format!("{error:#}"), "the newer copy was refused; the one in service stays");
                        path
                    }
                };
                // A request still on it keeps its open file; the volume holds two copies at most.
                if let Err(error) = std::fs::remove_file(&gone) {
                    tracing::warn!(path = %gone.display(), %error, "a copy no longer served was not removed");
                }
            }
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "the copies' store did not answer"
                );
            }
        }
    }
}

/// The key of the copy the init left, by the record beside it.
fn first_key(first: &Path) -> Option<String> {
    let record = std::fs::read(first.with_extension("json")).ok()?;
    serde_json::from_slice::<ServingFile<About>>(&record)
        .ok()
        .map(|record| record.key)
}

/// The copy the store's record names, taken beside the first, when it is not the `served` one.
async fn newer(
    source: &Source,
    served: Option<&str>,
) -> anyhow::Result<Option<(ServingFile<About>, PathBuf)>> {
    let store: ServingFileStore<About> =
        ServingFileStore::open(&source.store, &source.prefix, &source.scope, PARCEL_COPY).await?;
    let Some(record) = store.record_to_serve().await? else {
        return Ok(None);
    };
    if served == Some(record.key.as_str()) {
        return Ok(None);
    }
    let path = source
        .first
        .with_file_name(format!("taken-{}.duckdb", record.sha256));
    store.take(&record, &path).await?;
    Ok(Some((record, path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-24: one slow lot search held the copy's one connection, and every other search waited for it.
    #[test]
    fn a_read_does_not_wait_for_another() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("parcels.duckdb");
        duckdb::Connection::open(&path)?.execute_batch("CREATE TABLE t AS SELECT 1 AS n;")?;
        let copy = Copy::default();
        copy.serve(&path, &["t"])?;
        let opened = copy.now().context("no copy")?;
        let count = |connection: &duckdb::Connection| {
            connection.query_row("SELECT count(*) FROM t", [], |row| row.get::<_, i64>(0))
        };
        let first = opened.connect()?;
        first.execute_batch("BEGIN;")?;
        assert_eq!(count(&first)?, 1);
        let second = opened.connect()?;
        assert_eq!(count(&second)?, 1, "while the first has not ended");
        first.execute_batch("COMMIT;")?;
        Ok(())
    }

    /// The one number `sql` answers.
    fn number(
        sql: &'static str,
    ) -> impl FnOnce(&duckdb::Connection) -> anyhow::Result<i64> + Send + 'static {
        move |connection| Ok(connection.query_row(sql, [], |row| row.get(0))?)
    }

    #[tokio::test]
    async fn a_read_ends_with_its_asker_and_gives_its_turn_back() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("parcels.duckdb");
        duckdb::Connection::open(&path)?.execute_batch("CREATE TABLE t AS SELECT 1 AS n;")?;
        let copy = Copy::default();
        copy.serve(&path, &["t"])?;
        let opened = copy.now().context("no copy")?;
        let turns = Arc::new(tokio::sync::Semaphore::new(1));
        let endless = opened.read(
            Arc::clone(&turns).acquire_owned().await?,
            number("SELECT count(*) FROM range(10000000) a, range(10000000) b WHERE hash(a.range, b.range) = 1"),
        );
        let waited = tokio::time::timeout(Duration::from_millis(200), endless).await;
        assert!(waited.is_err(), "it is still running");
        let turn = tokio::time::timeout(Duration::from_secs(10), turns.acquire_owned())
            .await
            .context("the read runs on without its asker")??;
        assert_eq!(
            opened.read(turn, number("SELECT count(*) FROM t")).await?,
            1
        );
        Ok(())
    }
}
