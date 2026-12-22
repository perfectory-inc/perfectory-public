//! The publisher loop, the R2 smoke and inventory, and the broadcaster and object-storage
//! settings they read. Moved out of `main.rs` unchanged.

use super::{
    bail, fs, r2_smoke_object_key, runtime_environment, watch, Arc, Context, EventBroadcaster,
    LoggingBroadcaster, ObjectStorageSmokeReport, OutboxScope, OutboxWorker, Path, PgPool,
    PublisherConfig, R2ObjectStorage, WebhookBroadcaster,
};
use foundation_shared_kernel::settings;
use std::collections::BTreeMap;

pub(super) async fn run_publisher() -> anyhow::Result<()> {
    let database_url = settings::required("DATABASE_URL")?;
    let pool = PgPool::connect(&database_url)
        .await
        .context("failed to connect to database")?;
    // The tile release writes the runtime manifest, so the relay
    // delivers every event to its receivers and writes no object.
    let broadcaster = fallback_broadcaster()?;
    let config = PublisherConfig::default();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    // The catalog outbox; the listing outbox's relay is foundation-api's background task (listing_relay.rs).
    let worker = OutboxWorker::new(pool, broadcaster, config, OutboxScope::Catalog);
    let task = tokio::spawn(async move { worker.run(shutdown_rx).await });

    foundation_shared_kernel::stop::stopped().await;
    shutdown_tx
        .send(true)
        .context("failed to send shutdown signal")?;

    task.await.context("outbox worker task failed")??;

    Ok(())
}

pub(super) async fn run_r2_smoke() -> anyhow::Result<()> {
    let runtime_environment =
        runtime_environment::RuntimeEnvironment::from_env_with_execution_context()?;
    validate_runtime_r2_bucket(runtime_environment)?;
    let key = r2_smoke_object_key()?;
    let storage =
        R2ObjectStorage::from_env().context("failed to configure R2 object storage for smoke")?;
    let body = format!("foundation-platform r2 smoke\nkey={key}\n").into_bytes();
    let report = storage
        .round_trip_smoke(key, body)
        .await
        .context("R2 smoke round trip failed")?;

    tracing::info!(
        object_key = %report.key,
        bytes_verified = report.bytes_verified,
        put_request_count = report.put_request_count,
        get_request_count = report.get_request_count,
        delete_request_count = report.delete_request_count,
        "R2 smoke round trip succeeded"
    );

    if let Some(metrics_path) = settings::one("FOUNDATION_PLATFORM_R2_SMOKE_METRICS_PATH")? {
        write_r2_smoke_metrics(Path::new(&metrics_path), &report)?;
    }

    Ok(())
}

pub(super) async fn run_publisher_once() -> anyhow::Result<()> {
    let database_url = settings::required("DATABASE_URL")?;
    let pool = PgPool::connect(&database_url)
        .await
        .context("failed to connect to database")?;
    // The tile release writes the runtime manifest, so the relay
    // delivers every event to its receivers and writes no object.
    let broadcaster = fallback_broadcaster()?;
    let config = PublisherConfig::default();
    let max_retries = config.max_retries;
    // The catalog outbox; the listing outbox's relay is foundation-api's background task (listing_relay.rs).
    let scope = OutboxScope::Catalog;
    let stats = OutboxWorker::new(pool.clone(), broadcaster, config, scope)
        .tick()
        .await
        .context("catalog outbox publish-once tick failed")?;
    tracing::info!(
        scope = scope.label(),
        published = stats.published,
        retried = stats.retried,
        dead_lettered = stats.dead_lettered,
        "outbox publish-once succeeded"
    );
    let (delivered, retried, quarantined) = (stats.published, stats.retried, stats.dead_lettered);
    let pending = queue_left(&pool, scope, max_retries).await?;
    // What the ticks did and what they left, into the run's
    // materialization; the AWS asset warns when pending grows or a row was quarantined.
    let summary = serde_json::json!({
        "delivered": delivered,
        "retried": retried,
        "quarantined": quarantined,
        "pending": pending,
        "days_since_delivery": days_since_delivery(&pool).await?,
    });
    foundation_publisher_core::pipes::outcome(
        if delivered > 0 {
            "changed"
        } else {
            "unchanged"
        },
        Some(&summary),
    );
    Ok(())
}

/// Every source the Bronze ledger holds and how many days since its newest object some source delivered one: 0 for one
/// that delivered on the newest day. The relay runs after each collector, so its asset judges every source
/// (`orchestration/foundation_dagster/outbox.py` `sources_delivered`).
async fn days_since_delivery(pool: &PgPool) -> anyhow::Result<BTreeMap<String, i64>> {
    let rows: Vec<(String, i64)> = sqlx::query_as(DAYS_SINCE_DELIVERY_SQL)
        .fetch_all(pool)
        .await
        .context("failed to read each source's newest Bronze object")?;
    Ok(rows.into_iter().collect())
}

const DAYS_SINCE_DELIVERY_SQL: &str = "WITH landed AS (
         SELECT DISTINCT source_catalog_id, (collected_at AT TIME ZONE 'Asia/Seoul')::date AS day
         FROM catalog.bronze_object
     ), days AS (
         SELECT DISTINCT day FROM landed
     ), newest AS (
         SELECT source_catalog_id, max(day) AS day FROM landed GROUP BY source_catalog_id
     )
     SELECT source.slug, (SELECT count(*) FROM days WHERE days.day > newest.day)
     FROM newest
     JOIN catalog.source_catalog source ON source.id = newest.source_catalog_id";

/// An outbox's rows after a tick that a relay still owes: unpublished and under the retry limit.
async fn queue_left(pool: &PgPool, scope: OutboxScope, max_retries: i32) -> anyhow::Result<i64> {
    sqlx::query_scalar(&format!(
        "SELECT count(*) FROM {} WHERE published_at IS NULL AND retry_count < $1",
        scope.table_qualified()
    ))
    .bind(max_retries)
    .fetch_one(pool)
    .await
    .with_context(|| {
        format!(
            "failed to count what the {} outbox still owes",
            scope.label()
        )
    })
}

pub(super) fn write_r2_smoke_metrics(
    path: &Path,
    report: &ObjectStorageSmokeReport,
) -> anyhow::Result<()> {
    let parent = path
        .parent()
        .context("R2 smoke metrics path must have a parent directory")?;
    fs::create_dir_all(parent).with_context(|| {
        format!(
            "failed to create R2 smoke metrics directory {}",
            parent.display()
        )
    })?;
    fs::write(path, report.to_prometheus_metrics("live_r2_smoke"))
        .with_context(|| format!("failed to write R2 smoke metrics file {}", path.display()))
}

pub(super) fn fallback_broadcaster() -> anyhow::Result<Arc<dyn EventBroadcaster>> {
    let Some(raw_endpoint_specs) = settings::one("FOUNDATION_PLATFORM_OUTBOX_WEBHOOK_ENDPOINTS")?
    else {
        return Ok(Arc::new(LoggingBroadcaster));
    };
    let signature_secret =
        settings::required(foundation_shared_kernel::settings::names::OUTBOX_WEBHOOK_SECRET)?;

    let mut builder = WebhookBroadcaster::builder()
        .signature_secret(signature_secret.as_str())
        .context("invalid FOUNDATION_PLATFORM_OUTBOX_WEBHOOK_SECRET")?;
    for (name, url) in parse_webhook_endpoint_specs(raw_endpoint_specs.as_str())? {
        builder = builder
            .endpoint(name.as_str(), url.as_str())
            .context("invalid FOUNDATION_PLATFORM_OUTBOX_WEBHOOK_ENDPOINTS")?;
    }

    Ok(Arc::new(builder.build().context(
        "failed to configure outbox webhook broadcaster",
    )?))
}

pub(super) fn parse_webhook_endpoint_specs(raw: &str) -> anyhow::Result<Vec<(String, String)>> {
    let mut specs = Vec::new();
    for raw_part in raw.split(';') {
        let part = raw_part.trim();
        if part.is_empty() {
            continue;
        }

        let (name, url) = part
            .split_once('=')
            .context("webhook endpoint must use name=url format")?;
        let name = name.trim();
        let url = url.trim();
        if name.is_empty() {
            bail!("webhook endpoint name must not be empty");
        }
        if url.is_empty() {
            bail!("webhook endpoint url must not be empty");
        }

        specs.push((name.to_owned(), url.to_owned()));
    }

    if specs.is_empty() {
        bail!("at least one webhook endpoint is required");
    }

    Ok(specs)
}

pub(super) fn validate_runtime_r2_bucket(
    runtime_environment: runtime_environment::RuntimeEnvironment,
) -> anyhow::Result<()> {
    let bucket =
        settings::required(foundation_shared_kernel::settings::names::R2_LAKEHOUSE_BUCKET)?;
    runtime_environment::validate_foundation_r2_bucket(runtime_environment, &bucket)
}

#[cfg(test)]
mod tests {
    use super::{days_since_delivery, BTreeMap};

    /// A day on which no source delivered (the platform was paused) ages none of them.
    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_source_ages_by_the_days_another_one_delivered(
    ) -> foundation_disposable_database::TestResult {
        foundation_disposable_database::run_in_disposable_database(
            "days_since_delivery",
            |pool| async move {
                sqlx::migrate!("../../migrations").run(&pool).await?;
                sqlx::raw_sql(
                    "INSERT INTO catalog.source_catalog
                         (id, slug, name, provider, dataset_name, auth_kind, payload_format)
                     SELECT gen_random_uuid(), slug, slug, 'synthetic', slug, 'none', 'json'
                     FROM unnest(ARRAY['synthetic_moving', 'synthetic_silent', 'synthetic_never']) AS slug;
                     INSERT INTO catalog.ingestion_run (id, source_catalog_id, trigger, status)
                     SELECT gen_random_uuid(), id, 'test', 'succeeded' FROM catalog.source_catalog;
                     INSERT INTO catalog.bronze_object
                         (id, source_catalog_id, ingestion_run_id, dedupe_key, object_key, checksum_sha256,
                          content_type, size_bytes, collected_at, source_identity_key, snapshot_date,
                          snapshot_granularity, snapshot_basis)
                     SELECT gen_random_uuid(), source.id, run.id, landed.at::text, source.slug || '/' || landed.day,
                            repeat('a', 64), 'application/json', 1, landed.at, landed.at::text, landed.day,
                            'day', 'collected_at_fallback'
                     FROM (SELECT slug, day::date AS day, day::timestamptz AS at FROM (VALUES
                             ('synthetic_silent', '2099-01-01'), ('synthetic_moving', '2099-01-01'),
                             ('synthetic_moving', '2099-01-02'), ('synthetic_moving', '2099-01-20')
                           ) AS given (slug, day)) AS landed
                     JOIN catalog.source_catalog source USING (slug)
                     JOIN catalog.ingestion_run run ON run.source_catalog_id = source.id;",
                )
                .execute(&pool)
                .await?;
                let expected = [("synthetic_moving", 0), ("synthetic_silent", 2)]
                    .map(|(slug, days)| (slug.to_owned(), days));
                assert_eq!(days_since_delivery(&pool).await?, BTreeMap::from(expected));
                Ok(())
            },
        )
        .await
    }
}
