use listing_domain::repository::{ListingFilter, ListingMarkerCount, RepoError};
use sqlx::{PgPool, Row};

use super::filter_predicate::FilterPredicate;
use crate::error_map::map_sqlx_err;

pub(super) async fn count_listing_markers(
    pool: &PgPool,
    filter: ListingFilter,
) -> Result<ListingMarkerCount, RepoError> {
    let filter = FilterPredicate::render(&filter, "f", 1)?;
    let sql = format!(
        r"
        select
            count(*)::int8 as total_count,
            (select version from listing_marker_state) as projection_version,
            max(p.anchor_snapshot_id) as anchor_snapshot_id
        from listing_marker_projection p
        join listing f on f.id = p.listing_id
        where p.listing_status = 'active'
          and p.visibility_scope = 'public'
          and {predicate}
        ",
        predicate = filter.sql
    );
    let row = filter
        .bind(sqlx::query(&sql))
        .fetch_one(pool)
        .await
        .map_err(map_sqlx_err)?;

    Ok(ListingMarkerCount {
        total_count: row.try_get("total_count").map_err(map_sqlx_err)?,
        projection_version: row.try_get("projection_version").map_err(map_sqlx_err)?,
        anchor_snapshot_id: row.try_get("anchor_snapshot_id").map_err(map_sqlx_err)?,
    })
}
