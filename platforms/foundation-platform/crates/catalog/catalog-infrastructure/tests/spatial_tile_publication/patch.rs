//! A patch publication is an append-only Catalog fact the runtime manifest selects,
//! and the static unit's tile URL names the archive it serves.

use super::*;
use catalog_application::ports::CatalogRepository;
use catalog_infrastructure::{
    next_tile_patch_generation, publish_tile_patch, served_tile_patch, PgCatalogRepository,
    TilePatchArchive, TilePatchPublication,
};

const PATCHED_SNAPSHOT: &str = "80000000000000001";
const LATER_SNAPSHOT: &str = "80000000000000002";

fn archive(generation: u64) -> TilePatchArchive {
    TilePatchArchive {
        generation,
        sha256: "a".repeat(64),
        bytes: 10,
        tiles: 2,
        empty_tiles: 1,
    }
}

/// The complex unit's static source as the API serves it.
async fn served_source(pool: &PgPool) -> TestResult<catalog_domain::StaticPmtilesSource> {
    let manifest = PgCatalogRepository::new(pool.clone())
        .get_active_vector_tile_runtime_manifest()
        .await?
        .ok_or("no active runtime manifest")?;
    match &published_unit(&manifest, "complex")?.source {
        ActiveTileSource::StaticPmtiles(source) => Ok(source.clone()),
        ActiveTileSource::DynamicPostgis(_) => Err("complex is not static".into()),
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_patch_publication_moves_the_static_url_to_its_archive_and_the_rows_stay_facts(
) -> TestResult {
    run_in_production_database("tile_patch_publication", |admin| async move {
        let pool = login(&admin, PUBLISHER).await?;
        let (_, original) = readdress::seed_static_release(&admin, &pool).await?;
        let release = published_unit(&original, "complex")?.active_release_id;
        let base = served_source(&pool).await?;
        assert_eq!(base.patch_generation, None);
        assert_eq!(served_tile_patch(&pool, release).await?, None);
        assert_eq!(next_tile_patch_generation(&pool, release).await?, 1);

        let first = TilePatchPublication {
            generation: 1,
            gold_snapshot: PATCHED_SNAPSHOT.to_owned(),
            folded_through_change_seq: 0,
            patch: Some(archive(1)),
        };
        publish_tile_patch(&pool, release, None, &first).await?;
        let patched = served_source(&pool).await?;
        assert_eq!(patched.patch_generation, Some(1));
        assert_eq!(
            patched.tiles_url_template.as_str(),
            base.tiles_url_template
                .as_str()
                .replace("/{z}/{x}/{y}", "/p1/{z}/{x}/{y}")
        );
        assert_eq!(
            served_tile_patch(&pool, release).await?,
            Some(first.clone())
        );
        // The release and its serving generation stay; only the URL moves.
        assert_eq!(
            published_unit(&original, "complex")?.serving_generation,
            published_unit(
                &PgCatalogRepository::new(pool.clone())
                    .get_active_vector_tile_runtime_manifest()
                    .await?
                    .ok_or("no active runtime manifest")?,
                "complex"
            )?
            .serving_generation
        );

        // A publish that read an older selection is refused and writes nothing.
        let stale = TilePatchPublication {
            generation: 2,
            gold_snapshot: LATER_SNAPSHOT.to_owned(),
            folded_through_change_seq: 0,
            patch: Some(archive(2)),
        };
        assert!(publish_tile_patch(&pool, release, None, &stale)
            .await
            .is_err());
        assert_eq!(next_tile_patch_generation(&pool, release).await?, 2);

        // A snapshot with no tile change keeps the archive, and so the URL.
        let unchanged = TilePatchPublication {
            generation: 2,
            gold_snapshot: LATER_SNAPSHOT.to_owned(),
            folded_through_change_seq: 3,
            patch: Some(archive(1)),
        };
        publish_tile_patch(&pool, release, Some(1), &unchanged).await?;
        assert_eq!(
            served_source(&pool).await?.tiles_url_template,
            patched.tiles_url_template
        );
        assert_eq!(served_tile_patch(&pool, release).await?, Some(unchanged));

        // Append-only: a rollback is an earlier selection, never an edit.
        for statement in [
            "UPDATE catalog.vector_tile_patch SET gold_snapshot = '9'",
            "DELETE FROM catalog.vector_tile_patch",
            "TRUNCATE catalog.vector_tile_patch CASCADE",
        ] {
            assert!(
                sqlx::query(statement).execute(&admin).await.is_err(),
                "{statement}"
            );
        }
        // An archive above its publication, or a publication over a release the row does not name.
        assert!(sqlx::query(
            "INSERT INTO catalog.vector_tile_patch
                (release_id, publication_generation, gold_snapshot, folded_through_change_seq,
                 patch_generation, patch_sha256, patch_bytes, patch_tiles, patch_empty_tiles)
             VALUES ($1, 3, '1', 0, 4, repeat('a', 64), 1, 1, 0)",
        )
        .bind(release.as_uuid())
        .execute(&pool)
        .await
        .is_err());
        assert!(sqlx::query(
            "UPDATE catalog.vector_tile_runtime_manifest_unit
                SET patch_publication_generation = 7
              WHERE release_id = $1",
        )
        .bind(release.as_uuid())
        .execute(&pool)
        .await
        .is_err());
        Ok(())
    })
    .await
}
