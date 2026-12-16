use listing_domain::repository::{ListingFilter, ListingMarkerRegisteredFilter, RepoError};
use serde_json::Value;
use sqlx::{PgPool, Row};

use crate::error_map::map_sqlx_err;

pub(super) async fn register_listing_marker_filter(
    pool: &PgPool,
    filter: ListingFilter,
) -> Result<ListingMarkerRegisteredFilter, RepoError> {
    let filter_hash = filter.hash();
    let spec = filter.to_json();

    sqlx::query(
        r"
        insert into listing_marker_filter_registry (
            filter_hash,
            spec,
            created_at,
            last_used_at,
            request_count
        )
        values ($1, $2, now(), now(), 1)
        on conflict (filter_hash) do update set
            spec = excluded.spec,
            last_used_at = now(),
            request_count = listing_marker_filter_registry.request_count + 1
        ",
    )
    .bind(&filter_hash)
    .bind(spec)
    .execute(pool)
    .await
    .map_err(map_sqlx_err)?;

    Ok(ListingMarkerRegisteredFilter { filter_hash })
}

pub(super) async fn resolve_listing_marker_filter(
    pool: &PgPool,
    filter_hash: &str,
) -> Result<Option<ListingFilter>, RepoError> {
    let row = sqlx::query(
        r"
        update listing_marker_filter_registry
        set last_used_at = now(),
            request_count = request_count + 1
        where filter_hash = $1
        returning spec
        ",
    )
    .bind(filter_hash)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx_err)?;

    row.map(|row| {
        let spec: Value = row.try_get("spec").map_err(map_sqlx_err)?;
        ListingFilter::from_json(&spec).map_err(|e| RepoError::Database(e.to_string()))
    })
    .transpose()
}
