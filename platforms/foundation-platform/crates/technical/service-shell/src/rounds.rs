//! What a service does again and again beside its requests: a look for what waits, a reading that is a day old.
//!
//! A service says the name of a [`Round`], how often it is due, by when it is late, and the work; that one copy of the
//! service does it at a time, that it is tried again when it failed, and that someone is told when it is late are here
//! once. One that fails is a WARN line, for the next may be well. One that was not done once in its time is an ERROR
//! line, which the alarm counts.
//!
//! Its row (`service.round`) says when it is next due and when it was last done. No copy holds a connection or a lock
//! while it works: it moves the next time on, and a copy that dies leaves the round to whichever is there then. So work
//! that takes longer than its next try may be done by two at once, and has to bear it. A next time further off than the
//! round ever sets is not believed.

use std::{
    future::Future,
    time::{Duration, SystemTime},
};

use anyhow::{anyhow, Context as _};
use serde_json::Value;
use sqlx::PgPool;
use tokio::time::{sleep, timeout, Instant};

/// The least and the most time until a round that failed is tried again; it is its own time between two, within these.
const AGAIN: (Duration, Duration) = (Duration::from_secs(20), Duration::from_mins(10));
/// How long after an ERROR line a round that is still late has another.
const TOLD_AGAIN: Duration = Duration::from_hours(24);

/// A thing a service does again and again.
#[derive(Clone, Copy, Debug)]
pub struct Round {
    /// Its name among every service's: `member.roster`.
    pub name: &'static str,
    /// How long after one began the next is due; none for work that itself waits for what comes.
    pub every: Duration,
    /// How long it may go without being done once. Work that takes as long is given up.
    pub late: Duration,
}

/// Whose turn a round is.
enum Turn {
    /// This copy's. It was last done this long ago.
    Ours(Duration),
    /// Nobody's for this long.
    NotYet(Duration),
}

impl Round {
    /// Does `work` each time it is due, for as long as the service runs. What it did is a line, when it says any.
    pub async fn run<Doing>(self, pool: PgPool, work: impl Fn() -> Doing + Send + Sync)
    where
        Doing: Future<Output = anyhow::Result<Option<Value>>> + Send,
    {
        let mut deadline = Deadline::of(self.name, self.late);
        loop {
            sleep(self.once(&pool, &work, &mut deadline).await).await;
        }
    }

    /// Does `work` if it is due, and says how long until it is looked at again.
    async fn once<Doing>(
        self,
        pool: &PgPool,
        work: impl Fn() -> Doing + Send + Sync,
        deadline: &mut Deadline,
    ) -> Duration
    where
        Doing: Future<Output = anyhow::Result<Option<Value>>> + Send,
    {
        let began = Instant::now();
        let done = match self.turn(pool).await {
            Ok(Turn::NotYet(wait)) => return wait,
            Ok(Turn::Ours(ago)) => {
                deadline.done_ago(ago);
                timeout(self.late, work())
                    .await
                    .unwrap_or_else(|_| Err(anyhow!("it took too long")))
            }
            Err(error) => Err(error),
        };
        match done {
            Ok(did) => {
                deadline.done();
                if let Some(did) = did {
                    tracing::info!(round = self.name, %did, "a round was done");
                }
                let wait = self.every.saturating_sub(began.elapsed());
                // The work stands: done sooner again at worst.
                if let Err(error) = self.done(pool, wait).await {
                    let error = format!("{error:#}");
                    tracing::warn!(round = self.name, error, "a round's row was not written");
                }
                wait
            }
            Err(error) => {
                deadline.missed(&error);
                self.again().saturating_sub(began.elapsed())
            }
        }
    }

    fn again(self) -> Duration {
        self.every.clamp(AGAIN.0, AGAIN.1)
    }

    /// Takes the round if it is due: the next try is then [`again`](Self::again) from now, unless it is done before.
    async fn turn(self, pool: &PgPool) -> anyhow::Result<Turn> {
        let ago: Option<f64> = sqlx::query_scalar(
            "INSERT INTO service.round AS r (name, due_at) VALUES ($1, now() + make_interval(secs => $2)) \
             ON CONFLICT (done_by, name) DO UPDATE SET due_at = EXCLUDED.due_at \
                 WHERE r.due_at NOT BETWEEN now() AND now() + make_interval(secs => $3) \
             RETURNING extract(epoch FROM now() - r.done_at)::float8",
        )
        .bind(self.name)
        .bind(self.again().as_secs_f64())
        .bind(self.again().max(self.every).as_secs_f64())
        .fetch_optional(pool)
        .await
        .context("its turn")?;
        if let Some(ago) = ago {
            return Ok(Turn::Ours(seconds(ago)));
        }
        let wait: f64 = sqlx::query_scalar(
            "SELECT extract(epoch FROM due_at - now())::float8 FROM service.round \
             WHERE done_by = current_user AND name = $1",
        )
        .bind(self.name)
        .fetch_one(pool)
        .await
        .context("its next time")?;
        Ok(Turn::NotYet(seconds(wait)))
    }

    async fn done(self, pool: &PgPool, wait: Duration) -> sqlx::Result<()> {
        sqlx::query(
            "UPDATE service.round SET done_at = now(), due_at = now() + make_interval(secs => $2) \
             WHERE done_by = current_user AND name = $1",
        )
        .bind(self.name)
        .bind(wait.as_secs_f64())
        .execute(pool)
        .await?;
        Ok(())
    }
}

fn seconds(said: f64) -> Duration {
    Duration::try_from_secs_f64(said).unwrap_or_default()
}

/// By when a thing that is tried again and again has to be done once.
#[derive(Debug)]
pub struct Deadline {
    name: &'static str,
    late: Duration,
    done: SystemTime,
    told: Option<SystemTime>,
}

impl Deadline {
    /// What `name` names, late when it is not done once in `late`, from now.
    #[must_use]
    pub fn of(name: &'static str, late: Duration) -> Self {
        Self {
            name,
            late,
            done: SystemTime::now(),
            told: None,
        }
    }

    /// It is done.
    pub fn done(&mut self) {
        (self.done, self.told) = (SystemTime::now(), None);
    }

    /// It was last done so long `ago`, by whichever copy of the service.
    fn done_ago(&mut self, ago: Duration) {
        let done = SystemTime::now()
            .checked_sub(ago)
            .unwrap_or(SystemTime::UNIX_EPOCH);
        // Another copy did it since this one told of it.
        self.told = self.told.filter(|told| *told > done);
        self.done = done;
    }

    /// It was tried and not done: a WARN line, or an ERROR line when it is late and that was not told today.
    pub fn missed(&mut self, error: &anyhow::Error) {
        let since = |then: SystemTime| then.elapsed().unwrap_or_default();
        let (round, error, ago) = (self.name, format!("{error:#}"), since(self.done));
        if ago > self.late && self.told.is_none_or(|told| since(told) > TOLD_AGAIN) {
            self.told = Some(SystemTime::now());
            tracing::error!(
                round,
                error,
                last_done_seconds_ago = ago.as_secs(),
                "a round is late: it was not done once in its time"
            );
        } else {
            tracing::warn!(round, error, "a round is tried again");
        }
    }
}
