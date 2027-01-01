//! The engine the rule of a building's land runs on: it reads what it is given and no file.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::Context as _;
use axum::http::StatusCode;
use foundation_publisher_silver::duckdb_parquet_stage::open_engine;
use tokio::{runtime::Handle, sync::Semaphore, task::AbortHandle};

use crate::refusal::Refusal;

/// Reckonings at once. Few: they share the engine and the task's CPU with every other question.
const AT_ONCE: usize = 2;

/// The engine, one for every request.
#[derive(Clone)]
pub struct Engine {
    connection: Arc<Mutex<duckdb::Connection>>,
    turns: Arc<Semaphore>,
}

impl Engine {
    /// One that holds nothing.
    ///
    /// # Errors
    /// It does not start.
    pub fn open() -> anyhow::Result<Self> {
        Ok(Self {
            connection: Arc::new(Mutex::new(open_engine(None, None)?)),
            turns: Arc::new(Semaphore::new(AT_ONCE)),
        })
    }

    /// Runs `read` in its turn.
    ///
    /// # Errors
    /// It did not answer (503).
    pub async fn reckon<T: Send + 'static>(
        &self,
        read: impl FnOnce(&duckdb::Connection) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T, Refusal> {
        let answer = async {
            let turn = Arc::clone(&self.turns).acquire_owned().await?;
            run(self.connect()?, turn, read).await
        };
        answer.await.map_err(|error: anyhow::Error| {
            tracing::warn!(error = format!("{error:#}"), "the engine did not answer");
            let why = "the engine did not answer".to_owned();
            Refusal(StatusCode::SERVICE_UNAVAILABLE, why)
        })
    }

    /// A connection of the caller's own. Not `duckdb_parquet_stage`'s, which would log four lines a request.
    fn connect(&self) -> anyhow::Result<duckdb::Connection> {
        let connection = self
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        connection
            .try_clone()
            .context("no connection to the engine")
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
        tracing::warn!("a reckoning was stopped: its asker no longer waits");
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The one number `sql` answers.
    fn number(
        sql: &'static str,
    ) -> impl FnOnce(&duckdb::Connection) -> anyhow::Result<i64> + Send + 'static {
        move |connection| Ok(connection.query_row(sql, [], |row| row.get(0))?)
    }

    #[tokio::test]
    async fn a_read_ends_with_its_asker_and_gives_its_turn_back() -> anyhow::Result<()> {
        let engine = Engine {
            turns: Arc::new(Semaphore::new(1)),
            ..Engine::open()?
        };
        let endless = "SELECT count(*) FROM range(10000000) a, range(10000000) b WHERE hash(a.range, b.range) = 1";
        let soon = Duration::from_millis(200);
        let waited = tokio::time::timeout(soon, engine.reckon(number(endless))).await;
        assert!(waited.is_err(), "it is still running");
        let next = engine.reckon(number("SELECT 1"));
        let next = tokio::time::timeout(Duration::from_secs(10), next)
            .await
            .context("the read runs on without its asker")?;
        assert_eq!(next.map_err(|refused| anyhow::anyhow!("{refused:?}"))?, 1);
        Ok(())
    }
}
