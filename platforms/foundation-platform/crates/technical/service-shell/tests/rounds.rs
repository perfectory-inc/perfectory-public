//! What a service does again and again is done by one copy when it is due, and told when it is late.

use std::{
    future::pending,
    io::{self, Write},
    mem::take,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, PoisonError,
    },
    time::Duration,
};

use anyhow::bail;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use futures_util::future::join;
use service_shell::Round;
use sqlx::PgPool;
use tokio::time::timeout;

const HOUR: Duration = Duration::from_hours(1);
const ROUND: Round = Round {
    name: "test.round",
    every: HOUR,
    late: HOUR,
};

/// The lines of the log.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        let lines = self.0.lock();
        lines
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(line);
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Lines {
    /// How many there are of `level` since this was last asked.
    fn taken(&self, level: &str) -> usize {
        let said = take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner));
        let said = String::from_utf8_lossy(&said);
        let level = format!(r#""level":"{level}""#);
        said.lines().filter(|line| line.contains(&level)).count()
    }
}

/// The service runs `round` in two copies for a moment, and its work ends as `well` says: how often it was begun.
async fn runs(pool: &PgPool, round: Round, well: bool) -> usize {
    let begun = AtomicUsize::new(0);
    let work = || async {
        begun.fetch_add(1, Ordering::Relaxed);
        if !well {
            bail!("the other side is away");
        }
        Ok(None)
    };
    let copies = join(round.run(pool.clone(), work), round.run(pool.clone(), work));
    // No round ends by itself.
    assert!(timeout(Duration::from_secs(1), copies).await.is_err());
    begun.load(Ordering::Relaxed)
}

async fn hours_ago(pool: &PgPool, due: i32, done: i32) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE service.round SET due_at = now() - make_interval(hours => $1), \
         done_at = now() - make_interval(hours => $2)",
    )
    .bind(due)
    .bind(done)
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn one_copy_does_a_round_when_it_is_due() -> TestResult {
    run_in_production_database("shell_rounds_due", |admin| async move {
        assert_eq!(runs(&admin, ROUND, true).await, 1);
        // A copy that starts again does not do it again.
        assert_eq!(runs(&admin, ROUND, true).await, 0);
        hours_ago(&admin, 0, 1).await?;
        assert_eq!(runs(&admin, ROUND, true).await, 1);
        let next: bool = sqlx::query_scalar(
            "SELECT due_at > now() + interval '59 minutes' AND done_at > now() - interval '1 minute' FROM service.round",
        )
        .fetch_one(&admin)
        .await?;
        assert!(next);

        // One put off for longer than it ever waits is due: an hour and not a day.
        hours_ago(&admin, -24, 0).await?;
        assert_eq!(runs(&admin, ROUND, true).await, 1);

        // One that waits for what comes is due at once.
        let waits = Round {
            name: "test.waits",
            every: Duration::ZERO,
            ..ROUND
        };
        assert!(runs(&admin, waits, true).await > 2);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_service_puts_off_no_others_round() -> TestResult {
    run_in_production_database("shell_rounds_own", |admin| async move {
        let staff = login(&admin, "foundation_staff").await?;
        let listing = login(&admin, "foundation_listing").await?;
        assert_eq!(runs(&staff, ROUND, true).await, 1);
        let put_off = "UPDATE service.round SET due_at = 'infinity'";
        assert_eq!(
            sqlx::query(put_off).execute(&listing).await?.rows_affected(),
            0
        );
        let anothers = "INSERT INTO service.round (done_by, name, due_at) VALUES ('foundation_staff', 'x', now())";
        assert!(sqlx::query(anothers).execute(&listing).await.is_err());
        // One of the same name is its own.
        assert_eq!(runs(&listing, ROUND, true).await, 1);
        assert_eq!(runs(&staff, ROUND, true).await, 0);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_round_that_was_not_done_in_its_time_is_an_error_however_often_the_service_starts(
) -> TestResult {
    let lines = Lines::default();
    let to = lines.clone();
    let log = tracing_subscriber::fmt()
        .json()
        .with_writer(move || to.clone())
        .finish();
    let _log = tracing::subscriber::set_default(log);
    run_in_production_database("shell_rounds_late", |admin| async move {
        // It failed, and is not late: the next try is in ten minutes, not in an hour.
        assert_eq!(runs(&admin, ROUND, false).await, 1);
        assert_eq!(lines.taken("ERROR"), 0);
        let soon: bool = sqlx::query_scalar(
            "SELECT due_at BETWEEN now() + interval '9 minutes' AND now() + interval '10 minutes' FROM service.round",
        )
        .fetch_one(&admin)
        .await?;
        assert!(soon);

        // Each start is a copy that knows of none before it.
        hours_ago(&admin, 0, 2).await?;
        assert_eq!(runs(&admin, ROUND, false).await, 1);
        assert_eq!(lines.taken("ERROR"), 1);

        // Done once, it is late no more.
        hours_ago(&admin, 0, 2).await?;
        assert_eq!(runs(&admin, ROUND, true).await, 1);
        hours_ago(&admin, 0, 0).await?;
        assert_eq!(runs(&admin, ROUND, false).await, 1);
        assert_eq!(lines.taken("ERROR"), 0);

        // Work that never ends is given up, and is late.
        let hangs = Round {
            name: "test.hangs",
            late: Duration::from_millis(100),
            ..ROUND
        };
        let hung = hangs.run(admin.clone(), pending);
        assert!(timeout(Duration::from_secs(1), hung).await.is_err());
        assert_eq!(lines.taken("ERROR"), 1);

        // So is one whose store is away, which no row tells of.
        sqlx::query("DROP TABLE service.round").execute(&admin).await?;
        let lost = Round {
            late: Duration::ZERO,
            ..ROUND
        };
        assert_eq!(runs(&admin, lost, true).await, 0);
        assert_eq!(lines.taken("ERROR"), 2, "one of each copy");
        Ok(())
    })
    .await
}
