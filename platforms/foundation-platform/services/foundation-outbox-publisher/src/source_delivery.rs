//! `read-source-delivery`: how long each source has delivered nothing new, read from the Bronze ledger.

use anyhow::Context as _;
use foundation_shared_kernel::settings;
use sqlx::PgPool;
use std::collections::BTreeMap;

pub(super) async fn run() -> anyhow::Result<()> {
    let pool = PgPool::connect(&settings::required("DATABASE_URL")?)
        .await
        .context("failed to connect to database")?;
    let summary = serde_json::json!({
        "days_since_delivery": days_since_delivery(&pool).await?,
        "box_rows": box_rows(&pool).await?,
    });
    // The run's log is what prod-check reads.
    println!("read-source-delivery-summary-json {summary}");
    foundation_publisher_core::pipes::outcome("unchanged", Some(&summary));
    Ok(())
}

/// One-off, until the migration that drops the box: how many rows it holds of each kind, and of the replaced Bronze
/// objects how many the version ledger does not hold.
async fn box_rows(pool: &PgPool) -> anyhow::Result<Vec<serde_json::Value>> {
    sqlx::query_scalar(
        "SELECT jsonb_build_object('type', type, 'rows', count(*), 'first', min(occurred_at), 'last', max(occurred_at),
                    'only_here', count(*) FILTER (WHERE payload ? 'displaced_object_key' AND NOT EXISTS (
                        SELECT 1 FROM catalog.bronze_object_version AS version
                        WHERE version.prior_row->>'object_key' = box.payload->>'displaced_object_key')))
         FROM catalog.outbox_event AS box GROUP BY type ORDER BY type",
    )
    .fetch_all(pool)
    .await
    .context("failed to count the box's rows")
}

/// Every source the Bronze ledger holds and how many days since its newest object some source delivered one: 0 for one
/// that delivered on the newest day. The command runs after each collector, so its asset judges every source
/// (`orchestration/foundation_dagster/source_delivery.py`).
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

#[cfg(test)]
mod tests {
    use super::{days_since_delivery, BTreeMap};

    /// A day on which no source delivered (the platform was paused) ages none of them.
    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_source_ages_by_the_days_another_one_delivered(
    ) -> foundation_disposable_database::TestResult {
        foundation_disposable_database::run_in_production_database(
            "days_since_delivery",
            |admin| async move {
                let pool =
                    foundation_disposable_database::login(&admin, "foundation_publisher").await?;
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
                .execute(&admin)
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
