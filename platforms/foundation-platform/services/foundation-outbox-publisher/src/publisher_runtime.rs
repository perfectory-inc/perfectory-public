//! The publisher loop, the R2 smoke and inventory, and the broadcaster and object-storage
//! settings they read. Moved out of `main.rs` unchanged.

use super::{
    bail, fs, r2_smoke_object_key, runtime_environment, watch, Arc, Context, EventBroadcaster,
    LoggingBroadcaster, ObjectStorageSmokeReport, OutboxScope, OutboxWorker, Path, PgPool,
    PublisherConfig, R2ObjectStorage, WebhookBroadcaster,
};
use foundation_shared_kernel::settings;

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

    let tasks: Vec<_> = OutboxScope::ALL
        .into_iter()
        .map(|scope| {
            let worker = OutboxWorker::new(
                pool.clone(),
                receiver(scope, &pool, &broadcaster),
                config.clone(),
                scope,
            );
            let shutdown = shutdown_rx.clone();
            tokio::spawn(async move { worker.run(shutdown).await })
        })
        .collect();

    tokio::signal::ctrl_c()
        .await
        .context("failed to listen for shutdown signal")?;
    shutdown_tx
        .send(true)
        .context("failed to send shutdown signal")?;

    for task in tasks {
        task.await.context("outbox worker task failed")??;
    }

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
    let (mut delivered, mut retried, mut quarantined, mut pending) = (0, 0, 0, 0_i64);
    for scope in OutboxScope::ALL {
        let stats = OutboxWorker::new(
            pool.clone(),
            receiver(scope, &pool, &broadcaster),
            config.clone(),
            scope,
        )
        .tick()
        .await
        .with_context(|| format!("{} outbox publish-once tick failed", scope.label()))?;
        tracing::info!(
            scope = scope.label(),
            published = stats.published,
            retried = stats.retried,
            dead_lettered = stats.dead_lettered,
            "outbox publish-once succeeded"
        );
        delivered += stats.published;
        retried += stats.retried;
        quarantined += stats.dead_lettered;
        pending += queue_left(&pool, scope, max_retries).await?;
    }
    // What the ticks did and what they left, into the run's
    // materialization; the AWS asset warns when pending grows or a row was quarantined.
    let summary = serde_json::json!({
        "delivered": delivered,
        "retried": retried,
        "quarantined": quarantined,
        "pending": pending,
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

/// Who receives a scope's events: the listing outbox's go to the member service's inbox, the catalog's to `fallback`.
fn receiver(
    scope: OutboxScope,
    pool: &PgPool,
    fallback: &Arc<dyn EventBroadcaster>,
) -> Arc<dyn EventBroadcaster> {
    match scope {
        OutboxScope::Listing => Arc::new(super::member_inbox::MemberInbox::new(pool.clone())),
        OutboxScope::Catalog => fallback.clone(),
    }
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
