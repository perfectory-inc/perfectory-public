//! The database's migrations, and the ledger of those it has had.
//!
//! A set can be folded: every file up to one is replaced by one file of its version, `<version>_baseline.sql`, which makes
//! the same database. A folded set keeps a ledger of its own, named by that version, and leaves the one before as it was, so
//! the release before, which knows the files one by one, still runs on the database when a rollout goes back.

use anyhow::ensure;
use sqlx::{
    migrate::{Migration, Migrator},
    AssertSqlSafe, PgPool,
};

/// Every migration this binary was built with, embedded at compile time, for `foundation-migrate` to apply.
static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

/// What a file that folds those before it is named.
const BASELINE: &str = "baseline";

/// Every ledger of the database, the newest fold's first.
const LEDGERS: &str = "SELECT relname::text FROM pg_class WHERE relnamespace = 'public'::regnamespace AND relkind = 'r' \
     AND relname ~ '^_sqlx_migrations(_[0-9]+)?$' ORDER BY relname COLLATE \"C\" DESC";

/// Applies to the database what this binary was built with and it has not had.
///
/// # Errors
/// As [`apply`]'s.
pub async fn run(pool: &PgPool) -> anyhow::Result<()> {
    apply(pool, MIGRATOR.iter().cloned().collect()).await
}

/// Applies those of `files` the database has not had. One that stands where the baseline folds up to is noted as having it,
/// and the baseline does not run.
///
/// # Errors
/// A migration fails, the files are not those its ledger names, or it stands short of the baseline: the release before the
/// fold brings it there first.
pub async fn apply(pool: &PgPool, files: Vec<Migration>) -> anyhow::Result<()> {
    let mut migrator = Migrator::with_migrations(files);
    let first = migrator.iter().next();
    if let Some(base) = first
        .filter(|first| first.description == BASELINE)
        .map(|first| first.version)
    {
        let ledger = format!("_sqlx_migrations_{base}");
        migrator.dangerous_set_table_name(ledger.clone());
        let ledgers: Vec<String> = sqlx::query_scalar(LEDGERS).fetch_all(pool).await?;
        if let Some(before) = ledgers.first().filter(|_| !ledgers.contains(&ledger)) {
            let (last, whole): (Option<i64>, Option<bool>) = sqlx::query_as(AssertSqlSafe(
                format!("SELECT max(version), bool_and(success) FROM public.{before}"),
            ))
            .fetch_one(pool)
            .await?;
            ensure!(
                last == Some(base) && whole == Some(true),
                "the database stands at {last:?} and the baseline folds up to {base}: run the release before the fold first"
            );
            migrator.skip(pool, Some(base)).await?;
        }
    }
    Ok(migrator.run(pool).await?)
}
