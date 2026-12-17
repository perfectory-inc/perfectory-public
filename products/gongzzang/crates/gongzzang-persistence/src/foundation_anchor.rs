//! Foundation Platform anchor read-model import persistence.

use chrono::{DateTime, Utc};
use listing_domain::repository::RepoError;
use serde_json::Value;
use sqlx::PgPool;

use crate::error_map::map_sqlx_err;

/// Inbox status for inbound Foundation Platform events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundationPlatformEventInboxStatus {
    /// Event was accepted and does not need artifact import.
    Accepted,
    /// Event was accepted and waits for anchor artifact import.
    PendingImport,
    /// Event import is currently running.
    Processing,
    /// Event import finished successfully.
    Processed,
    /// Event import failed and needs inspection or retry.
    Failed,
}

impl FoundationPlatformEventInboxStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::PendingImport => "pending_import",
            Self::Processing => "processing",
            Self::Processed => "processed",
            Self::Failed => "failed",
        }
    }
}

/// Insert payload for a durable Foundation Platform event inbox row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundationPlatformEventInboxInsert {
    /// Foundation Platform event id.
    pub event_id: String,
    /// Foundation Platform event type.
    pub event_type: String,
    /// Event scope, initially `catalog`.
    pub scope: String,
    /// Gongzzang effect.
    pub effect: String,
    /// Initial processing status.
    pub status: FoundationPlatformEventInboxStatus,
    /// Full event payload for replay/debug.
    pub payload: Value,
    /// Anchor snapshot id for anchor imports.
    pub anchor_snapshot_id: Option<String>,
    /// Source geometry version for anchor imports.
    pub source_geometry_version: Option<String>,
}

/// Result of an inbox insert attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoundationPlatformEventInboxInsertResult {
    /// True when this call inserted the row; false when event id already existed.
    pub inserted: bool,
}

/// One validated Foundation Platform anchor artifact row.
#[derive(Debug, Clone, PartialEq)]
pub struct AnchorArtifactRow {
    /// Parcel identity.
    pub pnu: String,
    /// EPSG:4326 longitude.
    pub anchor_lng: f64,
    /// EPSG:4326 latitude.
    pub anchor_lat: f64,
    /// Anchor algorithm name.
    pub algorithm: String,
    /// Anchor algorithm version.
    pub algorithm_version: String,
    /// Source geometry checksum.
    pub source_geometry_checksum_sha256: String,
}

/// Batch import into Gongzzang's Foundation Platform anchor read model.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundationPlatformAnchorImport {
    /// Foundation Platform anchor snapshot id.
    pub anchor_snapshot_id: String,
    /// Foundation Platform source geometry version.
    pub source_geometry_version: String,
    /// Foundation Platform publish timestamp.
    pub foundation_platform_updated_at: DateTime<Utc>,
    /// Validated artifact rows.
    pub rows: Vec<AnchorArtifactRow>,
}

/// Import result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoundationPlatformAnchorImportReport {
    /// Rows inserted or updated in `parcel_marker_anchor`.
    pub upserted_anchor_count: u64,
}

/// Insert an inbound Foundation Platform event idempotently.
///
/// # Errors
///
/// Returns [`RepoError::Database`] when Postgres rejects the write.
pub async fn insert_inbox_event(
    pool: &PgPool,
    event: &FoundationPlatformEventInboxInsert,
) -> Result<FoundationPlatformEventInboxInsertResult, RepoError> {
    let result = sqlx::query(
        r"
        insert into foundation_platform_event_inbox (
            event_id, event_type, scope, effect, status, payload,
            anchor_snapshot_id, source_geometry_version
        )
        values ($1::uuid, $2, $3, $4, $5, $6, $7, $8)
        on conflict (event_id) do nothing
        ",
    )
    .bind(&event.event_id)
    .bind(&event.event_type)
    .bind(&event.scope)
    .bind(&event.effect)
    .bind(event.status.as_str())
    .bind(&event.payload)
    .bind(&event.anchor_snapshot_id)
    .bind(&event.source_geometry_version)
    .execute(pool)
    .await
    .map_err(map_sqlx_err)?;

    Ok(FoundationPlatformEventInboxInsertResult {
        inserted: result.rows_affected() == 1,
    })
}

/// Load the stored event payload for an inbound Foundation Platform event.
///
/// # Errors
///
/// Returns [`RepoError::Database`] when Postgres rejects the read.
pub async fn find_inbox_event_payload(
    pool: &PgPool,
    event_id: &str,
) -> Result<Option<Value>, RepoError> {
    sqlx::query_scalar(
        r"
        select payload
        from foundation_platform_event_inbox
        where event_id = $1::uuid
        ",
    )
    .bind(event_id)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx_err)
}

/// Load pending anchor import event ids for batch importer workers.
///
/// Includes `processing` rows so an importer process that exited after claiming
/// an event can be retried. Concurrent duplicate imports are still prevented by
/// the importer advisory lock.
///
/// # Errors
///
/// Returns [`RepoError::Database`] when Postgres rejects the read.
pub async fn find_pending_anchor_import_event_ids(
    pool: &PgPool,
    limit: i64,
) -> Result<Vec<String>, RepoError> {
    if limit <= 0 {
        return Ok(Vec::new());
    }

    sqlx::query_scalar(
        r"
        select event_id::text
        from foundation_platform_event_inbox
        where event_type = 'catalog.parcel_marker_anchor.snapshot.published.v1'
          and effect = 'enqueue_anchor_projection_import'
          and status in ('pending_import', 'processing')
        order by received_at asc, event_id asc
        limit $1
        ",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx_err)
}

/// Mark a pending or previously claimed Foundation Platform inbox event as processing.
///
/// Returns true when this call claimed the event, false when the event was
/// already processed, failed, or accepted.
///
/// # Errors
///
/// Returns [`RepoError::Database`] when Postgres rejects the update.
pub async fn mark_inbox_event_processing(pool: &PgPool, event_id: &str) -> Result<bool, RepoError> {
    let result = sqlx::query(
        r"
        update foundation_platform_event_inbox
        set status = $2,
            processed_at = null,
            failed_at = null,
            failure_reason = null
        where event_id = $1::uuid
          and status in ('pending_import', 'processing')
        ",
    )
    .bind(event_id)
    .bind(FoundationPlatformEventInboxStatus::Processing.as_str())
    .execute(pool)
    .await
    .map_err(map_sqlx_err)?;

    Ok(result.rows_affected() == 1)
}

/// Mark a processing Foundation Platform inbox event as processed.
///
/// # Errors
///
/// Returns [`RepoError::Database`] when the event does not exist, is not in the
/// processing state, or Postgres rejects the update.
pub async fn mark_inbox_event_processed(pool: &PgPool, event_id: &str) -> Result<(), RepoError> {
    let result = sqlx::query(
        r"
        update foundation_platform_event_inbox
        set status = $2,
            processed_at = now(),
            failed_at = null,
            failure_reason = null
        where event_id = $1::uuid
          and status = 'processing'
        ",
    )
    .bind(event_id)
    .bind(FoundationPlatformEventInboxStatus::Processed.as_str())
    .execute(pool)
    .await
    .map_err(map_sqlx_err)?;

    if result.rows_affected() == 1 {
        return Ok(());
    }
    Err(RepoError::Database(format!(
        "foundation platform event inbox row is not processing: event_id={event_id}"
    )))
}

/// Mark a processing Foundation Platform inbox event as failed.
///
/// # Errors
///
/// Returns [`RepoError::Database`] when the event does not exist, is not in the
/// processing state, or Postgres rejects the update.
pub async fn mark_inbox_event_failed(
    pool: &PgPool,
    event_id: &str,
    reason: &str,
) -> Result<(), RepoError> {
    let result = sqlx::query(
        r"
        update foundation_platform_event_inbox
        set status = $2,
            failed_at = now(),
            failure_reason = $3
        where event_id = $1::uuid
          and status = 'processing'
        ",
    )
    .bind(event_id)
    .bind(FoundationPlatformEventInboxStatus::Failed.as_str())
    .bind(reason)
    .execute(pool)
    .await
    .map_err(map_sqlx_err)?;

    if result.rows_affected() == 1 {
        return Ok(());
    }
    Err(RepoError::Database(format!(
        "foundation platform event inbox row is not processing: event_id={event_id}"
    )))
}

/// Upsert Foundation Platform anchor rows.
///
/// # Errors
///
/// Returns [`RepoError::Database`] when validation or Postgres persistence fails.
pub async fn import_anchor_rows(
    pool: &PgPool,
    import: &FoundationPlatformAnchorImport,
) -> Result<FoundationPlatformAnchorImportReport, RepoError> {
    let mut tx = pool.begin().await.map_err(map_sqlx_err)?;
    sqlx::query(
        r"
        create temporary table foundation_anchor_import_stage (
            pnu char(19) primary key,
            anchor_lng double precision not null,
            anchor_lat double precision not null,
            algorithm varchar(64) not null,
            algorithm_version varchar(128) not null,
            source_geometry_checksum_sha256 char(64) not null
        ) on commit drop
        ",
    )
    .execute(&mut *tx)
    .await
    .map_err(map_sqlx_err)?;

    for row in &import.rows {
        sqlx::query(
            r"
            insert into foundation_anchor_import_stage (
                pnu, anchor_lng, anchor_lat, algorithm, algorithm_version,
                source_geometry_checksum_sha256
            )
            values ($1, $2, $3, $4, $5, $6)
            on conflict (pnu) do update set
                anchor_lng = excluded.anchor_lng,
                anchor_lat = excluded.anchor_lat,
                algorithm = excluded.algorithm,
                algorithm_version = excluded.algorithm_version,
                source_geometry_checksum_sha256 = excluded.source_geometry_checksum_sha256
            ",
        )
        .bind(&row.pnu)
        .bind(row.anchor_lng)
        .bind(row.anchor_lat)
        .bind(&row.algorithm)
        .bind(&row.algorithm_version)
        .bind(&row.source_geometry_checksum_sha256)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;
    }

    let anchor_result = sqlx::query(
        r"
        insert into parcel_marker_anchor (
            pnu,
            anchor_point,
            algorithm,
            algorithm_version,
            anchor_snapshot_id,
            source_geometry_version,
            source_geometry_checksum_sha256,
            foundation_platform_updated_at,
            synced_at
        )
        select
            pnu,
            ST_SetSRID(ST_MakePoint(anchor_lng, anchor_lat), 4326),
            algorithm,
            algorithm_version,
            $1,
            $2,
            source_geometry_checksum_sha256,
            $3,
            now()
        from foundation_anchor_import_stage
        on conflict (pnu) do update set
            anchor_point = excluded.anchor_point,
            algorithm = excluded.algorithm,
            algorithm_version = excluded.algorithm_version,
            anchor_snapshot_id = excluded.anchor_snapshot_id,
            source_geometry_version = excluded.source_geometry_version,
            source_geometry_checksum_sha256 = excluded.source_geometry_checksum_sha256,
            foundation_platform_updated_at = excluded.foundation_platform_updated_at,
            synced_at = now()
        ",
    )
    .bind(&import.anchor_snapshot_id)
    .bind(&import.source_geometry_version)
    .bind(import.foundation_platform_updated_at)
    .execute(&mut *tx)
    .await
    .map_err(map_sqlx_err)?;

    tx.commit().await.map_err(map_sqlx_err)?;
    Ok(FoundationPlatformAnchorImportReport {
        upserted_anchor_count: anchor_result.rows_affected(),
    })
}
