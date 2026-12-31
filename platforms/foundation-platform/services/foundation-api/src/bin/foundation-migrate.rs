//! One-shot `SQLx` migration runner for the independent Foundation database.
//!
//! A database put back to an earlier time has lost the audit rows written since. They are in the record's copy (contract
//! `audit.copy`), and this puts them back before any service reads them.

use anyhow::{ensure, Context as _};
use foundation_shared_kernel::settings::{self, non_blank};
use service_shell::{commit, store_with};
use sqlx::{PgPool, Postgres, Transaction};

// The library's embedded migrator: defined once in `foundation_api` (`src/lib.rs`), which its tests run too.
use foundation_api::MIGRATOR;

/// The runner's settings: the database it migrates, as the migrator role, which owns the schema, and where the audit
/// record's copy is.
#[derive(clap::Args)]
struct Settings {
    /// The connection string, never printed.
    #[arg(long = "migrator-database-url", env = "FOUNDATION_MIGRATOR_DATABASE_URL", value_parser = non_blank, hide_env_values = true)]
    database_url: String,
    /// `s3://<bucket>/<prefix>/` of the audit record's copy. Without it nothing is put back.
    #[arg(long = "audit-copy", env = "FOUNDATION_AUDIT_COPY", value_parser = non_blank)]
    audit_copy: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let Settings {
        database_url,
        audit_copy,
    } = settings::load()?;
    service_shell::log();
    // A migration that waits for a table a query holds makes every later query wait behind it, so it gives up and the
    // rollout stops with the release before it still serving.
    let pool = store_with(&database_url, 1, &[("lock_timeout", "10s")]).await?;
    MIGRATOR.run(&pool).await?;
    if let Some(copy) = audit_copy {
        put_back(&pool, &copy)
            .await
            .context("the audit record is not whole")?;
    }
    pool.close().await;
    Ok(())
}

/// The number the next digest of the record has.
async fn next_digest(tx: &mut Transaction<'_, Postgres>) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT coalesce(max(digest_no), 0) + 1 FROM audit.digest")
        .fetch_one(&mut **tx)
        .await
}

/// Puts back every digest of the copy past the record's last, with its rows, all or none.
async fn put_back(pool: &PgPool, copy: &str) -> anyhow::Result<()> {
    let (bucket, prefix) = copy
        .strip_prefix("s3://")
        .and_then(|rest| rest.split_once('/'))
        .filter(|(_, prefix)| prefix.ends_with('/'))
        .with_context(|| format!("{copy} is not s3://<bucket>/<prefix>/"))?;
    let aws = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
    let client = aws_sdk_s3::Client::new(&aws);
    let mut tx = pool.begin().await?;
    let mut last = None;
    loop {
        let number = next_digest(&mut tx).await?;
        let key = format!("{prefix}{number}.jsonl");
        // Asked for by its versions: an object under a delete marker is not a missing one.
        let found = client
            .list_object_versions()
            .bucket(bucket)
            .prefix(&key)
            .send()
            .await
            .context("looking for the audit record's copy")?;
        let (kept, markers) = (found.versions(), found.delete_markers());
        if kept.is_empty() && markers.is_empty() {
            break;
        }
        ensure!(
            kept.len() == 1 && markers.is_empty(),
            "{key} was covered by another version or a delete marker"
        );
        // The hour's run may have made it while this looked, so it is asked again when nobody can.
        sqlx::query("LOCK TABLE audit.event, audit.digest IN SHARE ROW EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await?;
        if next_digest(&mut tx).await? != number {
            continue;
        }
        let object = client
            .get_object()
            .bucket(bucket)
            .key(&key)
            .send()
            .await
            .with_context(|| format!("reading {key}"))?;
        let body = object.body.collect().await?.into_bytes();
        let text = std::str::from_utf8(&body).with_context(|| format!("{key} is no text"))?;
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT action, count(*) FROM audit.take_back($1, $2) GROUP BY action ORDER BY action",
        )
        .bind(&key)
        .bind(text)
        .fetch_all(&mut *tx)
        .await
        .with_context(|| format!("putting {key} back"))?;
        tracing::warn!(
            digest = number,
            ?rows,
            "audit rows this database had lost are put back from the copy"
        );
        last = Some((key, body));
    }
    if let Some((key, body)) = last {
        sqlx::query("SELECT audit.record_move($1, sha256($2))")
            .bind(&key)
            .bind(&body[..])
            .execute(&mut *tx)
            .await
            .context("holding the record against its digests")?;
    }
    commit(tx).await?;
    Ok(())
}
