//! Every id in a release's `source_file_asset_ids` names a `catalog.file_asset` row, and that row
//! cannot be deleted while a release names it.

use super::readdress::assert_database_error;
use super::*;

const NAMED_ASSET_KEY: &str = "vector_tile_release_source_file_asset_file_asset_fkey";

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_release_names_only_file_assets_that_exist_and_keeps_them() -> TestResult {
    run_in_production_database("tile_release_source_assets", |admin| async move {
        let pool = login(&admin, PUBLISHER).await?;
        let born = birth(&pool, "parcels", PARCELS_SNAPSHOT).await?;
        let unit = published_unit(&born, "parcels")?;

        // No login may rewrite a release or remove a file asset, so the owner of the tables tries.
        let error = sqlx::query(
            "UPDATE catalog.vector_tile_release
             SET source_file_asset_ids = array_append(source_file_asset_ids, $2) WHERE id = $1",
        )
        .bind(unit.active_release_id.as_uuid())
        .bind(Uuid::new_v4())
        .execute(&admin)
        .await
        .expect_err("a release naming a missing file asset must be refused");
        assert_database_error(&error, "23503", Some(NAMED_ASSET_KEY));

        let named = unit
            .lineage
            .source_file_asset_ids
            .first()
            .ok_or("the registration names the object its archive was baked from")?;
        let error = sqlx::query("DELETE FROM catalog.file_asset WHERE id = $1")
            .bind(named.as_uuid())
            .execute(&admin)
            .await
            .expect_err("a named file asset must not be deletable");
        assert_database_error(&error, "23503", Some(NAMED_ASSET_KEY));
        Ok(())
    })
    .await
}
