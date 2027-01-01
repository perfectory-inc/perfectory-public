//! The deals' files by year the service answers from, and the newer ones it takes while it runs.
//!
//! The init container leaves the first copy and its record on the shared volume. From then on the service asks the
//! work store for the record now and then ([`follow`]) and, when it names another copy, takes it beside the first,
//! opens it on the same engine, and puts it in the old one's place. A request holds the copy it began with, so a
//! query running at that moment ends on the copy it started on, and the old copy closes with its last request.
//!
//! It is kept in parts (`ServingParts`, by kind and contract years) and is views over their open files. A newer one
//! opens the parts that moved and shares the others with the copy before it.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, PoisonError, RwLock,
    },
    time::Duration,
};

use anyhow::Context as _;
use axum::http::StatusCode;
use foundation_outbox::object_storage::{
    part_path, settle_parts, settled_parts, ServingFileKind, ServingFileStore, ServingParts,
    WorkStoreSettings,
};
use foundation_publisher_silver::duckdb_parquet_stage::open_engine;
use tokio::{
    runtime::Handle,
    sync::{AcquireError, OwnedSemaphorePermit, Semaphore},
    task::AbortHandle,
};

use crate::refusal::Refusal;

/// Reads at once of one kind. Few: every read shares the engine and the task's CPU, so those that take long wait for one
/// another, never another kind's for them.
const READS: usize = 2;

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
    opened: Arc<AtomicU64>,
    turns: Arc<Semaphore>,
}

/// One copy open on the service's engine; the engine lets go of its file and memory with this value.
pub struct Opened {
    connection: Mutex<duckdb::Connection>,
    name: String,
    /// The sha256 of its bytes; of its parts', one after another.
    sha256: String,
    /// The files its views read, when it is kept in parts: each closes with the last copy that reads it.
    parts: Vec<Arc<Self>>,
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
        // The copy too: a read stopped with its asker still ends on it.
        run(self.connect()?, (turn, Arc::clone(self)), read).await
    }
}

/// Runs `read` on `connection` off the request thread, holding `held` until it has really ended.
async fn run<T: Send + 'static>(
    connection: duckdb::Connection,
    held: impl Send + 'static,
    read: impl FnOnce(&duckdb::Connection) -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    let query = connection.interrupt_handle();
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
        Ok(Self {
            engine: Arc::new(Mutex::new(open_engine(None, None)?)),
            serving: Serving::default(),
            opened: Arc::default(),
            turns: Arc::new(Semaphore::new(READS)),
        })
    }

    /// Another kind's on the same engine, which has turns of its own.
    #[must_use]
    pub fn beside(&self) -> Self {
        Self {
            serving: Serving::default(),
            turns: Arc::new(Semaphore::new(READS)),
            ..self.clone()
        }
    }

    /// Runs `read` on the copy in service.
    ///
    /// # Errors
    /// There is none, or it did not answer (503).
    pub async fn read<T: Send + 'static>(
        &self,
        read: impl FnOnce(&duckdb::Connection) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T, Refusal> {
        let copy = self.now().ok_or_else(unavailable)?;
        let turn = self.turn().await.map_err(|_| unavailable())?;
        copy.read(turn, read).await.map_err(unanswered)
    }

    /// Runs `read` on the engine, which reads what it is given alone.
    ///
    /// # Errors
    /// It did not answer (503).
    pub async fn reckon<T: Send + 'static>(
        &self,
        read: impl FnOnce(&duckdb::Connection) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T, Refusal> {
        let turn = self.turn().await.map_err(|_| unavailable())?;
        let connection = self.clone_engine().map_err(unanswered)?;
        run(connection, turn, read).await.map_err(unanswered)
    }

    /// A connection of the caller's own. Not `duckdb_parquet_stage`'s, which would log four lines a request.
    fn clone_engine(&self) -> anyhow::Result<duckdb::Connection> {
        let engine = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(engine.try_clone()?)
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

    /// What the copy in service holds, as one text: it changes with it. None while there is none.
    pub fn edition(&self) -> Option<String> {
        self.now().map(|now| now.sha256.clone())
    }

    /// Serves the copy that lies where `source` keeps it, and says whether one does.
    pub fn serve_first(&self, source: &Source) -> anyhow::Result<bool> {
        let Some(record) = settled_parts::<About>(&source.first) else {
            return Ok(false);
        };
        self.serve_parts(&source.first, &record, &source.tables())?;
        Ok(true)
    }

    /// Serves the `record`'s parts, which `dir` holds, from the next request on: a view for each of `tables`, over the
    /// parts named `<table>-…`, with each row's `place` in the order its part was written in. The copy in service stays when a part does not open or a table has none.
    pub fn serve_parts<T>(
        &self,
        dir: &Path,
        record: &ServingParts<T>,
        tables: &[&str],
    ) -> anyhow::Result<()> {
        let now = self.now();
        let mut parts = Vec::new();
        let mut views = BTreeMap::<&str, Vec<String>>::new();
        for (name, file) in &record.parts {
            let mut held = now.iter().flat_map(|now| &now.parts);
            let part = match held.find(|part| part.sha256 == file.sha256) {
                Some(open) => Arc::clone(open),
                None => Arc::new(self.attach(&part_path(dir, file), file.sha256.clone())?),
            };
            let table = name
                .split_once('-')
                .map_or(name.as_str(), |(table, _)| table);
            views.entry(table).or_default().push(format!(
                "SELECT *, rowid AS place FROM {}.{table}",
                part.name
            ));
            parts.push(part);
        }
        let copy = self.attach_as("':memory:'", "", record.edition(), parts)?;
        let connection = copy.connect()?;
        for (table, parts) in views {
            connection.execute_batch(&format!(
                "CREATE VIEW {table} AS {};",
                parts.join(" UNION ALL ")
            ))?;
        }
        drop(connection);
        self.put_in_service(copy, tables)
            .with_context(|| format!("the parts of {} are not served", dir.display()))
    }

    /// The file at `path`, open on the engine.
    fn attach(&self, path: &Path, sha256: String) -> anyhow::Result<Opened> {
        let file = format!("'{}'", path.display().to_string().replace('\'', "''"));
        self.attach_as(&file, "(READ_ONLY)", sha256, Vec::new())
            .with_context(|| format!("failed to open the copy {}", path.display()))
    }

    /// `database` attached under a name of its own, not ATTACH OR REPLACE: `DuckDB` does not document what that does to a
    /// query running on the copy replaced.
    fn attach_as(
        &self,
        database: &str,
        options: &str,
        sha256: String,
        parts: Vec<Arc<Opened>>,
    ) -> anyhow::Result<Opened> {
        let name = format!("copy_{}", self.opened.fetch_add(1, Ordering::Relaxed));
        let connection = self.clone_engine()?;
        connection.execute_batch(&format!("ATTACH {database} AS {name} {options};"))?;
        Ok(Opened {
            connection: Mutex::new(connection),
            name,
            sha256,
            parts,
        })
    }

    /// Puts `copy` in the place of the one in service when it has every one of `tables`.
    fn put_in_service(&self, copy: Opened, tables: &[&str]) -> anyhow::Result<()> {
        let connection = copy.connect()?;
        for table in tables {
            connection
                .execute_batch(&format!("SELECT * FROM {table} LIMIT 1;"))
                .with_context(|| format!("it has no {table}"))?;
        }
        drop(connection);
        *self.serving.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(copy));
        Ok(())
    }
}

/// The work store the lanes leave their copies in, under one prefix.
#[derive(Clone, Debug)]
pub struct Store {
    pub settings: WorkStoreSettings,
    pub prefix: String,
}

/// Where one kind of copy comes from and lies.
#[derive(Clone, Debug)]
pub struct Source {
    /// Its place in the store.
    pub kind: ServingFileKind,
    /// The directory of the copy the init left, if it had one to leave, and of its record.
    pub first: PathBuf,
    /// The tables the service reads of it: a copy without one is not served.
    pub tables: Vec<String>,
}

impl Source {
    fn tables(&self) -> Vec<&str> {
        self.tables.iter().map(String::as_str).collect()
    }

    /// Which copy lies there.
    fn held(&self) -> Option<String> {
        settled_parts::<About>(&self.first).map(|record| record.edition())
    }
}

/// Leaves the copy the store's record names where `source` keeps it, unless it lies there, and says whether one does.
pub async fn leave(store: &Store, source: &Source) -> anyhow::Result<bool> {
    let held = source.held();
    let Some(taken) = newer(store, source, held.as_deref()).await? else {
        return Ok(held.is_some());
    };
    settle_parts(&source.first, &taken)?;
    let bytes: u64 = taken.parts.values().map(|part| part.bytes).sum();
    tracing::info!(kind = %source.kind.name, bytes, "a copy is on the volume");
    Ok(true)
}

/// Takes each newer copy the store's record names, for as long as the service runs. A copy that cannot be taken or
/// opened is told and asked again; the one in service answers meanwhile.
pub async fn follow(copy: Copy, store: Store, source: Source) {
    let mut served = source.held();
    let mut asked = tokio::time::interval(ASK_EVERY);
    asked.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        asked.tick().await;
        match newer(&store, &source, served.as_deref()).await {
            Ok(None) => {}
            Ok(Some(taken)) => {
                let edition = taken.edition();
                let taken = Arc::new(taken);
                let swapped = {
                    let (taken, copy) = (Arc::clone(&taken), copy.clone());
                    let source = source.clone();
                    tokio::task::spawn_blocking(move || {
                        copy.serve_parts(&source.first, &taken, &source.tables())
                    })
                    .await
                    .map_err(anyhow::Error::from)
                    .and_then(std::convert::identity)
                };
                // Where a container started again in its task reads it with no init before it.
                let settled = match swapped {
                    Ok(()) => {
                        tracing::info!(kind = %source.kind.name, copy = %edition, "a newer copy is in service");
                        served = Some(edition);
                        settle_parts(&source.first, &*taken)
                    }
                    Err(error) => {
                        tracing::error!(kind = %source.kind.name, copy = %edition, error = format!("{error:#}"), "the newer copy was refused; the one in service stays");
                        let held = settled_parts::<About>(&source.first);
                        held.map_or(Ok(()), |held| settle_parts(&source.first, &held))
                    }
                };
                if let Err(error) = settled {
                    tracing::warn!(%error, "the volume holds files no copy in service reads");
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

/// The copy the store's record names, its parts taken beside those of the first, when it is not the `served` one.
async fn newer(
    store: &Store,
    source: &Source,
    served: Option<&str>,
) -> anyhow::Result<Option<ServingParts<About>>> {
    let store: ServingFileStore<About> =
        ServingFileStore::open(&store.settings, &store.prefix, &[], source.kind.clone()).await?;
    let Some(record) = store.parts().await? else {
        return Ok(None);
    };
    if served == Some(record.edition().as_str()) {
        return Ok(None);
    }
    store.take_parts(&record, &source.first).await?;
    Ok(Some(record))
}

fn unavailable() -> Refusal {
    Refusal(
        StatusCode::SERVICE_UNAVAILABLE,
        "the copy is unavailable".to_owned(),
    )
}

#[expect(clippy::needless_pass_by_value, reason = "what `map_err` gives")]
fn unanswered(error: anyhow::Error) -> Refusal {
    tracing::warn!(error = format!("{error:#}"), "the copy did not answer");
    unavailable()
}

/// Whether the copy's `table` has `column`: as [`holds`], for a table that gained one.
pub fn holds_column(
    connection: &duckdb::Connection,
    table: &str,
    column: &str,
) -> anyhow::Result<bool> {
    Ok(connection.query_row(
        "SELECT count(*) = 1 FROM duckdb_columns() \
         WHERE database_name = current_database() AND table_name = ? AND column_name = ?",
        [table, column],
        |row| row.get(0),
    )?)
}

/// Whether the copy has `table`: the service is deployed before the lane writes a copy with a new one.
pub fn holds(connection: &duckdb::Connection, table: &str) -> anyhow::Result<bool> {
    Ok(connection.query_row(
        "SELECT count(*) = 1 FROM information_schema.tables WHERE table_catalog = current_database() AND table_name = ?",
        [table],
        |row| row.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use foundation_outbox::object_storage::ServingFile;

    use super::*;

    /// A copy whose one part is the table `t` of one row, and the directory its file lies in.
    fn of_one_row() -> anyhow::Result<(Copy, tempfile::TempDir)> {
        let dir = tempfile::tempdir()?;
        let copy = Copy::open()?;
        copy.serve_parts(dir.path(), &record_of(dir.path(), &[("t-1", 1)])?, &["t"])?;
        Ok((copy, dir))
    }

    /// 2026-12-24: one slow lot search held the copy's one connection, and every other search waited for it.
    #[test]
    fn a_read_does_not_wait_for_another() -> anyhow::Result<()> {
        let (copy, _dir) = of_one_row()?;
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
    async fn reads_of_one_kind_leave_another_its_turns() -> anyhow::Result<()> {
        let (deals, _dir) = of_one_row()?;
        let sites = deals.beside();
        let soon = Duration::from_millis(100);
        let mut held = Vec::new();
        while let Ok(turn) = tokio::time::timeout(soon, deals.turn()).await {
            held.push(turn?);
        }
        assert_eq!(held.len(), READS);
        let one = number("SELECT 1");
        assert_eq!(
            sites
                .reckon(one)
                .await
                .map_err(|refused| anyhow::anyhow!("{refused:?}"))?,
            1
        );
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
        let (copy, _dir) = of_one_row()?;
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

    /// The files of `parts` (name, value) in `dir`, each a table of its kind's name, and their record.
    fn record_of(dir: &Path, parts: &[(&str, i64)]) -> anyhow::Result<ServingParts<()>> {
        let mut record = ServingParts {
            parts: BTreeMap::new(),
            retired: Vec::new(),
        };
        for (part, value) in parts {
            let sha256 = format!("{part}-{value}");
            let file = ServingFile {
                key: sha256.clone(),
                sha256,
                bytes: 1,
                previous: None,
                about: (),
            };
            let path = part_path(dir, &file);
            if !path.exists() {
                let table = part.split_once('-').context("no kind")?.0;
                duckdb::Connection::open(&path)?
                    .execute_batch(&format!("CREATE TABLE {table} AS SELECT {value} AS v;"))?;
            }
            record.parts.insert((*part).to_owned(), file);
        }
        Ok(record)
    }

    /// The parts of a kind answer as one table; a newer record opens the part that moved and no other, while a request
    /// on the copy before it reads what it began with.
    #[test]
    fn a_part_that_moved_is_opened_alone() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let copy = Copy::open()?;
        let kinds = ["land", "factory"];
        let sum = |held: &Opened, kind: &str| -> anyhow::Result<i64> {
            Ok(held.connect()?.query_row(
                &format!("SELECT CAST(sum(v) AS BIGINT) FROM {kind}"),
                [],
                |row| row.get(0),
            )?)
        };
        let first = [("factory-2099", 100), ("land-2098", 1), ("land-2099", 10)];
        copy.serve_parts(dir.path(), &record_of(dir.path(), &first)?, &kinds)?;
        let asked = copy.now().context("no copy")?;
        assert_eq!((sum(&asked, "land")?, sum(&asked, "factory")?), (11, 100));

        let second = [("factory-2099", 100), ("land-2098", 1), ("land-2099", 20)];
        copy.serve_parts(dir.path(), &record_of(dir.path(), &second)?, &kinds)?;
        let now = copy.now().context("no copy")?;
        assert_eq!((sum(&now, "land")?, sum(&asked, "land")?), (21, 11));
        let shared: Vec<bool> = asked
            .parts
            .iter()
            .zip(&now.parts)
            .map(|(before, after)| Arc::ptr_eq(before, after))
            .collect();
        assert_eq!(shared, [true, true, false]);
        assert_ne!(asked.sha256, now.sha256);

        // The part replaced closes with the last request on it.
        let replaced = Arc::downgrade(&asked.parts[2]);
        drop(asked);
        assert!(replaced.upgrade().is_none());
        let none_of_a_kind = record_of(dir.path(), &second[1..])?;
        assert!(copy
            .serve_parts(dir.path(), &none_of_a_kind, &kinds)
            .is_err());
        let still = copy.now().context("no copy")?;
        assert_eq!(sum(&still, "land")?, 21);
        Ok(())
    }

    /// A copy a request still reads stays open; its files are let go with the last request, not with the process.
    #[test]
    fn a_replaced_copy_is_let_go_with_its_last_request() -> anyhow::Result<()> {
        let (copy, dir) = of_one_row()?;
        let open = || -> anyhow::Result<i64> {
            let databases =
                "SELECT count(*) FROM duckdb_databases() WHERE database_name LIKE 'copy_%'";
            let engine = copy.clone_engine()?;
            Ok(engine.query_row(databases, [], |row| row.get(0))?)
        };
        // The views and the file of their one part.
        let asked = copy.now().context("no copy")?;
        let next = |value| record_of(dir.path(), &[("t-1", value)]);
        copy.serve_parts(dir.path(), &next(2)?, &["t"])?;
        assert_eq!(open()?, 4);
        drop(asked);
        assert_eq!(open()?, 2);
        // A copy refused for a table it lacks is let go too.
        assert!(copy
            .serve_parts(dir.path(), &next(3)?, &["absent"])
            .is_err());
        assert_eq!(open()?, 2);
        Ok(())
    }
}
