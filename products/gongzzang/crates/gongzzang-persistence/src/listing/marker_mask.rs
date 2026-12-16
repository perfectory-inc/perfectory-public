use listing_domain::repository::{
    ListingMarkerMask, ListingMarkerMaskEncoding, ListingMarkerMaskQuery, RepoError,
};
use sqlx::{PgPool, Row};

use super::filter_predicate::FilterPredicate;
use crate::error_map::map_sqlx_err;

pub(super) async fn find_listing_marker_mask(
    pool: &PgPool,
    query: ListingMarkerMaskQuery,
) -> Result<ListingMarkerMask, RepoError> {
    let filter = FilterPredicate::render(&query.filter, "f", 4)?;
    let sql = format!(
        r"
        WITH matching AS (
            SELECT
                p.marker_id,
                p.anchor_snapshot_id
            FROM listing_marker_projection p
            JOIN listing f ON f.id = p.listing_id
            WHERE p.listing_status = 'active'
              AND p.visibility_scope = 'public'
              AND {predicate}
              AND ST_Intersects(
                  ST_Transform(p.anchor_point, 3857),
                  ST_TileEnvelope($1, $2, $3)
              )
        )
        SELECT
            COALESCE(array_agg(marker_id ORDER BY marker_id), ARRAY[]::text[]) AS marker_ids,
            (SELECT version FROM listing_marker_state) AS projection_version,
            max(anchor_snapshot_id) AS anchor_snapshot_id
        FROM matching
        ",
        predicate = filter.sql
    );
    let row = filter
        .bind(
            sqlx::query(&sql)
                .bind(i32::from(query.z))
                .bind(i32::try_from(query.x).map_err(|e| RepoError::Database(e.to_string()))?)
                .bind(i32::try_from(query.y).map_err(|e| RepoError::Database(e.to_string()))?),
        )
        .fetch_one(pool)
        .await
        .map_err(map_sqlx_err)?;

    Ok(ListingMarkerMask {
        encoding: ListingMarkerMaskEncoding::Show,
        marker_ids: row.try_get("marker_ids").map_err(map_sqlx_err)?,
        projection_version: row.try_get("projection_version").map_err(map_sqlx_err)?,
        anchor_snapshot_id: row.try_get("anchor_snapshot_id").map_err(map_sqlx_err)?,
    })
}
