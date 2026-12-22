//! The registry copy the service answers from, and the newer one it takes while it runs.
//!
//! The init container leaves the first copy and its record on the shared volume. From then on the service asks the
//! work store for the record now and then ([`follow`]) and, when it names another copy, takes it beside the first,
//! opens it on the same engine, and puts it in the old one's place. A request holds the copy it began with, so a
//! query running at that moment ends on the copy it started on, and the old copy closes with its last request.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, PoisonError, RwLock,
    },
    time::Duration,
};

use anyhow::Context as _;
use foundation_outbox::object_storage::{
    write_record, ServingFile, ServingFileKind, ServingFileStore, WorkStoreSettings,
};
use foundation_publisher_silver::duckdb_parquet_stage::open_engine;
use tokio::{
    runtime::Handle,
    sync::{AcquireError, OwnedSemaphorePermit, Semaphore},
    task::AbortHandle,
};

/// Reads of the registry copy at once; the next waits its turn. The edge's allowance is each visitor's, not the sum's.
const COPY_READS: usize = 16;
/// Reads at once of each copy beside it. Few: every read shares the engine and the task's CPU, so reads that take long
/// wait for one another, never a search or a place for them.
const BESIDE_READS: usize = 2;

/// How often the work store's record is asked: the lane writes a copy a day at most.
const ASK_EVERY: Duration = Duration::from_secs(300);

/// What a copy's record says beside its file: its lane's to know, told in the log as it is.
type About = serde_json::Map<String, serde_json::Value>;

type Serving = Arc<RwLock<Option<Arc<Opened>>>>;

/// The copy in service, shared by every request, and the one engine every copy is opened on: two copies are open at
/// once while one takes the other's place, under one memory limit (`open_engine`'s).
#[derive(Clone)]
pub struct Copy {
    engine: Arc<Mutex<duckdb::Connection>>,
    serving: Serving,
    /// Every kind's copy on the engine, this one's too, in the order they were made.
    kinds: Arc<Mutex<Vec<Serving>>>,
    opened: Arc<AtomicU64>,
    turns: Arc<Semaphore>,
}

/// One copy open on the service's engine; the engine lets go of its file and memory with this value.
pub struct Opened {
    connection: Mutex<duckdb::Connection>,
    name: String,
    /// The sha256 of its bytes, by the record it came with.
    sha256: Option<String>,
}

impl Drop for Opened {
    fn drop(&mut self) {
        let detached = self
            .connection
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .execute_batch(&format!("DETACH {};", self.name));
        if let Err(error) = detached {
            tracing::error!(copy = %self.name, %error, "a copy no longer served stays open");
        }
    }
}

impl Opened {
    /// A connection of the caller's own: `DuckDB` runs the reads of several connections at once, those of one in turn.
    /// The lock is held for the clone alone, as the driver's own pool does (duckdb `r2d2.rs`), so no read waits for
    /// another's query.
    pub fn connect(&self) -> anyhow::Result<duckdb::Connection> {
        let connection = self
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_clone()?;
        // `USE` is the connection's, `ATTACH` the engine's.
        connection.execute_batch(&format!("USE {};", self.name))?;
        Ok(connection)
    }

    /// Runs `read` on a connection of its own off the request thread, holding `turn` until it has really ended. The
    /// read ends with its asker: dropping this future (the router's time limit, a closed connection) stops it.
    pub async fn read<T: Send + 'static>(
        self: &Arc<Self>,
        turn: OwnedSemaphorePermit,
        read: impl FnOnce(&duckdb::Connection) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let connection = self.connect()?;
        let query = connection.interrupt_handle();
        // The copy too: a read stopped with its asker still ends on it.
        let held = (turn, Arc::clone(self));
        let task = tokio::task::spawn_blocking(move || {
            let _held = held;
            let connection = connection;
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
    /// The engine, with no copy yet.
    pub fn open() -> anyhow::Result<Self> {
        let serving = Serving::default();
        Ok(Self {
            engine: Arc::new(Mutex::new(open_engine(None, None)?)),
            kinds: Arc::new(Mutex::new(vec![Arc::clone(&serving)])),
            serving,
            opened: Arc::default(),
            turns: Arc::new(Semaphore::new(COPY_READS)),
        })
    }

    /// Another kind of copy on the same engine: one memory limit holds every kind, and each has turns of its own.
    #[must_use]
    pub fn beside(&self) -> Self {
        let serving = Serving::default();
        self.kinds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Arc::clone(&serving));
        Self {
            engine: Arc::clone(&self.engine),
            kinds: Arc::clone(&self.kinds),
            serving,
            opened: Arc::clone(&self.opened),
            turns: Arc::new(Semaphore::new(BESIDE_READS)),
        }
    }

    /// A turn to read this copy, held to the read's end.
    pub async fn turn(&self) -> Result<OwnedSemaphorePermit, AcquireError> {
        Arc::clone(&self.turns).acquire_owned().await
    }

    /// The copy a request reads, to its end.
    pub fn now(&self) -> Option<Arc<Opened>> {
        self.serving
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// What every kind's copies in service hold, as one text: it changes when any of them does. Of every kind, not of
    /// the ones a route reads: a route that reads one more needs no word here. `None` when a copy came with no record.
    pub fn edition(&self) -> Option<String> {
        let kinds = self
            .kinds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let held: Option<Vec<String>> = kinds
            .iter()
            .map(|serving| {
                let opened = serving.read().unwrap_or_else(PoisonError::into_inner);
                opened
                    .as_ref()
                    .map_or_else(|| Some("none".to_owned()), |opened| opened.sha256.clone())
            })
            .collect();
        held.map(|held| held.join(" "))
    }

    /// Opens the copy at `path`, the record beside it, and serves it from the next request on; the one in service
    /// stays when it does not open or lacks one of `tables`.
    pub fn serve(&self, path: &Path, tables: &[&str]) -> anyhow::Result<()> {
        self.serve_as(path, tables, first_record(path).map(|record| record.sha256))
    }

    /// [`Self::serve`], the copy's bytes known by `sha256`.
    fn serve_as(&self, path: &Path, tables: &[&str], sha256: Option<String>) -> anyhow::Result<()> {
        // A name of its own for each copy, not ATTACH OR REPLACE: DuckDB does not document what that does to a query
        // running on the copy replaced. A plain clone: `clone_engine`'s would log four lines a request.
        let name = format!("copy_{}", self.opened.fetch_add(1, Ordering::Relaxed));
        let connection = self
            .engine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_clone()?;
        connection
            .execute_batch(&format!(
                "ATTACH '{}' AS {name} (READ_ONLY);",
                path.display().to_string().replace('\'', "''")
            ))
            .with_context(|| format!("failed to open the parcel copy {}", path.display()))?;
        let opened = Opened {
            connection: Mutex::new(connection),
            name,
            sha256,
        };
        let connection = opened.connect()?;
        for table in tables {
            connection
                .execute_batch(&format!("SELECT * FROM {table} LIMIT 1;"))
                .with_context(|| format!("the parcel copy {} has no {table}", path.display()))?;
        }
        drop(connection);
        *self.serving.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(opened));
        Ok(())
    }
}

/// Where the service follows its copies.
#[derive(Clone, Debug)]
pub struct Source {
    pub store: WorkStoreSettings,
    pub prefix: String,
    pub scope: Vec<String>,
    pub kind: ServingFileKind,
    /// The copy the init left, if it had one to leave; its record is beside it.
    pub first: PathBuf,
}

/// Takes each newer copy the store's record names, for as long as the service runs. A copy that cannot be taken or
/// opened is told and asked again; the one in service answers meanwhile.
pub async fn follow(copy: Copy, source: Source, tables: Vec<String>) {
    let mut served = first_record(&source.first).map(|record| record.key);
    let mut asked = tokio::time::interval(ASK_EVERY);
    asked.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        asked.tick().await;
        match newer(&source, served.as_deref()).await {
            Ok(None) => {}
            Ok(Some((record, path))) => {
                let (serving, tables, opened) = (copy.clone(), tables.clone(), path.clone());
                let sha256 = record.sha256.clone();
                let swapped = tokio::task::spawn_blocking(move || {
                    let tables: Vec<&str> = tables.iter().map(String::as_str).collect();
                    serving.serve_as(&opened, &tables, Some(sha256))
                })
                .await
                .map_err(anyhow::Error::from)
                .and_then(std::convert::identity);
                match swapped {
                    Ok(()) => {
                        tracing::info!(copy = %record.key, about = ?record.about, "a newer copy is in service");
                        if let Err(error) = keep(&record, &path, &source.first) {
                            tracing::warn!(
                                error = format!("{error:#}"),
                                "the copy in service is not where a restart reads it"
                            );
                        }
                        served = Some(record.key);
                    }
                    Err(error) => {
                        tracing::error!(copy = %record.key, error = format!("{error:#}"), "the newer copy was refused; the one in service stays");
                        if let Err(error) = std::fs::remove_file(&path) {
                            tracing::warn!(path = %path.display(), %error, "a refused copy was not removed");
                        }
                    }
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

/// Puts the copy now in service in the first one's place with its record: a container started again in its task reads
/// it there, with no init before it, and the volume holds two copies at most while one is taken. A request still on the
/// copy replaced keeps its open file.
fn keep(record: &ServingFile<About>, taken: &Path, first: &Path) -> anyhow::Result<()> {
    std::fs::rename(taken, first)
        .with_context(|| format!("failed to move a copy to {}", first.display()))?;
    write_record(record, &first.with_extension("json"))?;
    Ok(())
}

/// The record of the copy the init left, beside it.
fn first_record(first: &Path) -> Option<ServingFile<About>> {
    let record = std::fs::read(first.with_extension("json")).ok()?;
    serde_json::from_slice(&record).ok()
}

/// The copy the store's record names, taken beside the first, when it is not the `served` one.
async fn newer(
    source: &Source,
    served: Option<&str>,
) -> anyhow::Result<Option<(ServingFile<About>, PathBuf)>> {
    let store: ServingFileStore<About> = ServingFileStore::open(
        &source.store,
        &source.prefix,
        &source.scope,
        source.kind.clone(),
    )
    .await?;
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
        let copy = Copy::open()?;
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

    #[tokio::test]
    async fn reads_of_a_copy_beside_leave_the_registry_its_turns() -> anyhow::Result<()> {
        let registry = Copy::open()?;
        let (deals, nearby) = (registry.beside(), registry.beside());
        let soon = Duration::from_millis(100);
        let mut held = Vec::new();
        while let Ok(turn) = tokio::time::timeout(soon, deals.turn()).await {
            held.push(turn?);
        }
        assert_eq!(held.len(), BESIDE_READS);
        for other in [&registry, &nearby] {
            let turn = tokio::time::timeout(soon, other.turn())
                .await
                .context("a read waits for another kind's")?;
            held.push(turn?);
        }
        drop(held);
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
        let copy = Copy::open()?;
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

    /// A copy a request still reads stays open; its file is let go with the last request, not with the process.
    #[test]
    fn a_replaced_copy_is_let_go_with_its_last_request() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let copy = Copy::open()?;
        let open = || -> anyhow::Result<i64> {
            Ok(copy
                .engine
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .query_row(
                    "SELECT count(*) FROM duckdb_databases() WHERE database_name LIKE 'copy_%'",
                    [],
                    |row| row.get(0),
                )?)
        };
        let write = |name: &str, value: i64| -> anyhow::Result<PathBuf> {
            let path = dir.path().join(name);
            duckdb::Connection::open(&path)?
                .execute_batch(&format!("CREATE TABLE t AS SELECT {value} AS v"))?;
            Ok(path)
        };
        let read = |held: &Opened| -> anyhow::Result<i64> {
            Ok(held
                .connect()?
                .query_row("SELECT v FROM t", [], |row| row.get(0))?)
        };
        copy.serve(&write("first.duckdb", 1)?, &["t"])?;
        let asked = copy.now().context("no copy")?;
        copy.serve(&write("second.duckdb", 2)?, &["t"])?;
        assert_eq!((read(&asked)?, open()?), (1, 2));
        drop(asked);
        assert_eq!(open()?, 1);
        // A copy refused for a table it lacks is let go too.
        assert!(copy.serve(&write("third.duckdb", 3)?, &["absent"]).is_err());
        assert_eq!(open()?, 1);
        let now = copy.now().context("no copy")?;
        assert_eq!(read(&now)?, 2);
        Ok(())
    }

    /// 2026-12-22: ECS starts a stopped container again in its task, and the first copy was gone by then.
    #[test]
    fn a_container_started_again_finds_the_copy_it_served_last() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let (first, taken) = (
            dir.path().join("parcels.duckdb"),
            dir.path().join("taken-b.duckdb"),
        );
        std::fs::write(&first, "a")?;
        std::fs::write(&taken, "b")?;
        let record = ServingFile {
            key: "copies/99/parcels-b.duckdb".to_owned(),
            sha256: "b".to_owned(),
            bytes: 1,
            previous: None,
            about: About::new(),
        };
        keep(&record, &taken, &first)?;
        assert_eq!(std::fs::read_to_string(&first)?, "b");
        assert!(!taken.exists());
        assert_eq!(
            first_record(&first).map(|record| record.key).as_deref(),
            Some("copies/99/parcels-b.duckdb")
        );
        Ok(())
    }
}
