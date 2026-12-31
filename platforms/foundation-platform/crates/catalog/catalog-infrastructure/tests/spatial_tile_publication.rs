//! `PostgreSQL` tests for the v2 single-source publication transaction.
//!
//! Each test runs against its own copy of the production database rather than the shared harness one.
//! That is not a preference: `catalog.promote_vector_tile_runtime_manifest` refuses a manifest whose
//! unit count differs from `count(*)` over `catalog.vector_tile_publication_unit`, so a unit another
//! test left behind would make every publication here fail for a reason that has nothing to do with
//! the code under test.

#![allow(clippy::expect_used, clippy::too_many_lines, clippy::unwrap_used)]

use std::{collections::BTreeMap, sync::Arc};

use catalog_application::{
    ports::{
        CatalogUnitOfWork, LakehouseBakeSilverSource, PromoteTileLayerStaticCommand,
        RecordVectorTileBuildResultCommand, RegisterLakehouseTileUnitCommand,
        StartLakehouseBakeCommand,
    },
    PromoteTileLayerStatic, VectorTileBuildLifecycle,
};
use catalog_domain::{
    static_file_asset_id_for_build, static_release_id_for_build, static_release_martin_source_id,
    static_release_pmtiles_object_key, ActiveTileSource, BuildEvidenceDigest,
    CanonicalIcebergSnapshotId, CatalogError, CatalogMutationKind, FeatureIdProperty,
    PmtilesChecksum, PublicationUnit, RuntimeTileLayer, RuntimeTilesUrlTemplate, ServingGeneration,
    ValidatedPmtilesArtifact, VectorTileBuildKind, VectorTileBuildOutcome, VectorTileBuildStatus,
    VectorTileRuntimeManifest, CATALOG_MUTATION_FINGERPRINT_SCHEMA_VERSION,
};
use catalog_infrastructure::PgCatalogUnitOfWork;
use foundation_shared_kernel::ids::{
    FileAssetId, StaffId, VectorTileBuildJobId, VectorTileReleaseId,
};
use foundation_shared_kernel::vector_tile_manifest::vector_tile_runtime_manifest_object_key;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use foundation_disposable_database::{login, run_in_production_database, TestResult};

#[path = "spatial_tile_publication/idempotency.rs"]
mod idempotency;
#[path = "spatial_tile_publication/lakehouse_bake.rs"]
mod lakehouse_bake;
#[path = "spatial_tile_publication/readdress.rs"]
mod readdress;
#[path = "spatial_tile_publication/source_file_asset.rs"]
mod source_file_asset;
#[path = "spatial_tile_publication/unit_birth.rs"]
mod unit_birth;
#[path = "spatial_tile_publication/vocabulary.rs"]
mod vocabulary;

/// The role the tile bakes publish as.
const PUBLISHER: &str = "foundation_publisher";

/// The rows a unit's registration leaves: its release, its layer, the pointer and a manifest whose
/// file has its identity before anything is written to it.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_first_publication_leaves_a_complete_manifest() -> TestResult {
    run_in_production_database("tile_first_publication", |admin| async move {
        let pool = login(&admin, PUBLISHER).await?;
        let command = birth_command("parcels", PARCELS_SNAPSHOT, "birth-parcels")?;
        let manifest = unit_of_work(&pool)
            .register_lakehouse_tile_unit(command.clone())
            .await?;

        assert_eq!(manifest.schema_version, 2);
        assert_eq!(manifest.manifest_generation.value(), 1);
        assert_eq!(manifest.publication_units.len(), 1);

        let unit = published_unit(&manifest, "parcels")?;
        assert_eq!(unit.active_release_id, command.artifact.release_id);
        assert_eq!(unit.serving_generation.value(), 1);
        assert_eq!(
            unit.canonical_iceberg_snapshot_id.as_str(),
            PARCELS_SNAPSHOT
        );
        let ActiveTileSource::StaticPmtiles(source) = &unit.source;
        assert_eq!(source.pmtiles_object_key, command.artifact.object_key);
        assert_eq!(unit.layers.len(), 1);
        let release_id = unit.active_release_id.as_uuid();

        assert_eq!(
            active_pointer(&pool).await?,
            manifest.current_version.as_uuid()
        );

        let unit_row = sqlx::query(
            "SELECT active_release_id, active_data_revision, serving_generation
             FROM catalog.vector_tile_publication_unit
             WHERE unit_key = 'parcels'",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!(
            unit_row.try_get::<Option<Uuid>, _>("active_release_id")?,
            Some(release_id)
        );
        assert_eq!(
            unit_row.try_get::<Option<Uuid>, _>("active_data_revision")?,
            Some(unit.data_revision.as_uuid())
        );
        assert_eq!(unit_row.try_get::<i64, _>("serving_generation")?, 1);

        let layer_ids: Vec<String> = sqlx::query_scalar(
            "SELECT layer_id FROM catalog.vector_tile_release_layer
             WHERE release_id = $1 ORDER BY layer_id",
        )
        .bind(release_id)
        .fetch_all(&pool)
        .await?;
        assert_eq!(layer_ids, vec!["parcels".to_owned()]);

        // The immutable manifest's `file_asset` identity is preallocated at the derived key, so the
        // create-only projection written later cannot land anywhere else.
        let object_key: Option<String> = sqlx::query_scalar(
            "SELECT asset.object_key
             FROM catalog.vector_tile_runtime_manifest AS manifest
             JOIN catalog.file_asset AS asset ON asset.id = manifest.manifest_file_asset_id
             WHERE manifest.id = $1",
        )
        .bind(manifest.current_version.as_uuid())
        .fetch_optional(&pool)
        .await?;
        assert_eq!(
            object_key,
            Some(vector_tile_runtime_manifest_object_key(
                manifest.current_version
            ))
        );
        Ok(())
    })
    .await
}

/// The static vertical slice consumes artifact facts only from the build ledger.
///
/// The promotion command deliberately has no release id, file asset id, checksum, size, URL,
/// snapshot, or layer set. If this test publishes those values, the transaction necessarily read
/// them from the build row and copied the input release's immutable layers.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_validated_build_is_the_only_source_of_static_release_object_facts() -> TestResult {
    run_in_production_database("tile_static_build_promotion", |admin| async move {
        let pool = login(&admin, PUBLISHER).await?;
        let born = birth(&pool, "complex", FIRST_SNAPSHOT).await?;
        let input = published_unit(&born, "complex")?;

        let uow = Arc::new(unit_of_work(&pool));
        let lifecycle = VectorTileBuildLifecycle::new(uow.clone());
        let build_job_id = lifecycle
            .start_lakehouse_bake(bake_command(
                "complex",
                input.active_release_id,
                COMPLEX_SNAPSHOT,
                "build-complex-1",
            )?)
            .await?;

        let release_id = static_release_id_for_build(build_job_id);
        let file_asset_id = static_file_asset_id_for_build(build_job_id);
        let source_id = static_release_martin_source_id("complex", release_id);
        let object_key = static_release_pmtiles_object_key("complex", release_id);

        let result = unit_result("complex", build_job_id, TILES)?;
        let VectorTileBuildOutcome::Validated { artifact, evidence } = result.outcome.clone()
        else {
            return Err("unit_result always reports a validated build".into());
        };
        let wrong_release = VectorTileReleaseId::new(Uuid::now_v7());
        let wrong_source_id = static_release_martin_source_id("complex", wrong_release);
        let wrong = lifecycle
            .record_result(RecordVectorTileBuildResultCommand {
                outcome: VectorTileBuildOutcome::Validated {
                    evidence,
                    artifact: ValidatedPmtilesArtifact {
                        release_id: wrong_release,
                        object_key: static_release_pmtiles_object_key("complex", wrong_release),
                        tiles_url_template: RuntimeTilesUrlTemplate::new(format!(
                            "{TILES}/{wrong_source_id}/{{z}}/{{x}}/{{y}}"
                        ))?,
                        ..artifact
                    },
                },
                ..result.clone()
            })
            .await
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(wrong.contains("build-derived"), "got: {wrong}");

        lifecycle.record_result(result).await?;
        let promoted = PromoteTileLayerStatic::new(uow)
            .execute(unit_promotion("complex", build_job_id, input, "promote-1"))
            .await?;

        let unit = published_unit(&promoted, "complex")?;
        assert_eq!(unit.active_release_id, release_id);
        assert_eq!(
            serde_json::to_value(&unit.layers)?,
            serde_json::to_value(&input.layers)?
        );
        let ActiveTileSource::StaticPmtiles(source) = &unit.source;
        let checksum = "c".repeat(64);
        assert_eq!(source.martin_source_id, source_id);
        assert_eq!(source.pmtiles_object_key, object_key);
        assert_eq!(source.pmtiles_file_asset_id, file_asset_id);
        assert_eq!(source.pmtiles_sha256, checksum);
        assert_eq!(source.pmtiles_bytes, ARTIFACT_SIZE);

        let row = sqlx::query(
            "SELECT status, result_release_id, result_pmtiles_file_asset_id,
                    result_pmtiles_sha256, result_pmtiles_bytes
             FROM catalog.vector_tile_build_job WHERE id = $1",
        )
        .bind(build_job_id.as_uuid())
        .fetch_one(&pool)
        .await?;
        assert_eq!(row.try_get::<String, _>("status")?, "promoted");
        assert_eq!(
            row.try_get::<Uuid, _>("result_release_id")?,
            release_id.as_uuid()
        );
        assert_eq!(
            row.try_get::<Uuid, _>("result_pmtiles_file_asset_id")?,
            file_asset_id.as_uuid()
        );
        assert_eq!(
            row.try_get::<String, _>("result_pmtiles_sha256")?.trim(),
            checksum
        );
        assert_eq!(
            u64::try_from(row.try_get::<i64, _>("result_pmtiles_bytes")?)?,
            ARTIFACT_SIZE
        );

        let active: Uuid = sqlx::query_scalar(
            "SELECT active_release_id FROM catalog.vector_tile_publication_unit
             WHERE unit_key = 'complex'",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!(active, release_id.as_uuid());
        Ok(())
    })
    .await
}

/// Both halves of the compare-and-swap: the release observed, and the generation it was observed at.
///
/// Either being stale must lose without moving anything. The release id alone is not the state: a
/// preserved release can be selected again, so one id can be active twice.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_stale_observation_loses_the_compare_and_swap_and_moves_nothing() -> TestResult {
    run_in_production_database("tile_stale_observation", |admin| async move {
        let pool = login(&admin, PUBLISHER).await?;
        let born = birth(&pool, "parcels", PARCELS_SNAPSHOT).await?;
        let input = published_unit(&born, "parcels")?;
        let build_job_id = validated_bake(&pool, "parcels", input, NEXT_SNAPSHOT).await?;
        let promoter = PromoteTileLayerStatic::new(Arc::new(unit_of_work(&pool)));

        let stale_release = promoter
            .execute(PromoteTileLayerStaticCommand {
                expected_active_release_id: VectorTileReleaseId::new(Uuid::now_v7()),
                ..unit_promotion("parcels", build_job_id, input, "promote-stale-release")
            })
            .await
            .expect_err("a stale release must lose the compare-and-swap");
        assert!(
            matches!(
                &stale_release,
                CatalogError::VectorTileServingStateConflict { unit_key, current, .. }
                    if unit_key == "parcels" && current.contains("generation=1")
            ),
            "got: {stale_release:?}"
        );

        let stale_generation = promoter
            .execute(PromoteTileLayerStaticCommand {
                expected_serving_generation: ServingGeneration::new(7)?,
                ..unit_promotion("parcels", build_job_id, input, "promote-stale-generation")
            })
            .await
            .expect_err("a generation the build did not capture must lose the compare-and-swap");
        assert!(
            matches!(
                &stale_generation,
                CatalogError::InvalidVectorTileRuntimeManifest(message)
                    if message.contains("captured at start")
            ),
            "got: {stale_generation:?}"
        );

        assert_eq!(
            active_pointer(&pool).await?,
            born.current_version.as_uuid(),
            "a refused promotion must not move the pointer"
        );
        let serving_generation: i64 = sqlx::query_scalar(
            "SELECT serving_generation FROM catalog.vector_tile_publication_unit
             WHERE unit_key = 'parcels'",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!(serving_generation, 1);
        assert_eq!(manifest_count(&pool).await?, 1);
        assert_eq!(release_count(&pool).await?, 1);
        Ok(())
    })
    .await
}

/// The completeness rule, and what it does *not* cost.
///
/// One unit changes but the manifest names every unit, because the gate rejects
/// `next_unit_count <> publication_unit_count`. The carried unit keeps both its release and its
/// serving generation: the value tracks one unit's source selection, and a carry-forward changes
/// nothing about it. Asserted rather than described because the gate used to demand
/// `unit.serving_generation + 1` from every selected unit, which made per-unit invalidation
/// meaningless — every publication invalidated every unit.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn publishing_one_unit_carries_every_other_unit_into_the_new_manifest() -> TestResult {
    run_in_production_database("tile_carry_forward", |admin| async move {
        let pool = login(&admin, PUBLISHER).await?;
        let first = birth(&pool, "parcels", PARCELS_SNAPSHOT).await?;
        let parcels = published_unit(&first, "parcels")?;
        let second = birth(&pool, "complex", COMPLEX_SNAPSHOT).await?;

        assert_eq!(second.manifest_generation.value(), 2);
        assert_eq!(second.publication_units.len(), 2);
        let carried = published_unit(&second, "parcels")?;
        assert_eq!(
            carried.active_release_id, parcels.active_release_id,
            "the untouched unit keeps its release"
        );
        assert_eq!(carried.data_revision, parcels.data_revision);
        assert_eq!(
            carried.serving_generation.value(),
            1,
            "a carried unit's source selection did not change, so its generation does not move"
        );
        let complex = published_unit(&second, "complex")?;
        assert_eq!(complex.serving_generation.value(), 1);

        // Switching the first unit again now has to carry the second one, in the other direction.
        // Its expectation is still generation 1 — publishing `complex` did not invalidate it.
        let third = bake(&pool, "parcels", carried, NEXT_SNAPSHOT).await?;

        assert_eq!(third.manifest_generation.value(), 3);
        assert_eq!(third.publication_units.len(), 2);
        let switched = published_unit(&third, "parcels")?;
        assert_ne!(switched.active_release_id, parcels.active_release_id);
        assert_ne!(switched.data_revision, parcels.data_revision);
        assert_eq!(switched.serving_generation.value(), 2);
        let carried_back = published_unit(&third, "complex")?;
        assert_eq!(carried_back.data_revision, complex.data_revision);
        assert_eq!(
            carried_back.serving_generation.value(),
            1,
            "the global manifest advanced three times; `complex` was switched once"
        );

        assert_eq!(
            active_pointer(&pool).await?,
            third.current_version.as_uuid()
        );
        Ok(())
    })
    .await
}

/// Two builds of the *same* unit from one observed state: exactly one may commit.
///
/// The loser has to learn that its input was replaced rather than receive a serialization failure,
/// because the two mean different things to a caller: a new bake is the fix, not retrying this one.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn two_edits_to_one_unit_from_one_observed_state_leave_exactly_one_winner() -> TestResult {
    run_in_production_database("tile_same_unit_race", |admin| async move {
        let pool = login(&admin, PUBLISHER).await?;
        let born = birth(&pool, "parcels", PARCELS_SNAPSHOT).await?;
        let input = published_unit(&born, "parcels")?;

        // Two different snapshots, one observed state. Distinct snapshots keep the release uniqueness
        // key out of it, so the compare-and-swap is the only thing that can decide.
        let left_build = validated_bake(&pool, "parcels", input, NEXT_SNAPSHOT).await?;
        let right_build = validated_bake(&pool, "parcels", input, FOURTH_SNAPSHOT).await?;
        let promoter = PromoteTileLayerStatic::new(Arc::new(unit_of_work(&pool)));
        let (left, right) = tokio::join!(
            promoter.execute(unit_promotion("parcels", left_build, input, "promote-left")),
            promoter.execute(unit_promotion(
                "parcels",
                right_build,
                input,
                "promote-right"
            )),
        );

        let (winner, loser) = match (left, right) {
            (Ok(winner), Err(loser)) | (Err(loser), Ok(winner)) => (winner, loser),
            (Ok(_), Ok(_)) => {
                return Err("both promotions committed; the compare-and-swap did not hold".into())
            }
            (Err(left), Err(right)) => {
                return Err(format!("neither promotion committed: {left}; {right}").into())
            }
        };
        assert!(
            matches!(
                &loser,
                CatalogError::InvalidVectorTileRuntimeManifest(message)
                    if message.contains("superseded")
            ),
            "the loser must learn its input was replaced, not that the database serialized: {loser:?}"
        );

        assert_eq!(winner.manifest_generation.value(), 2);
        assert_eq!(
            published_unit(&winner, "parcels")?
                .serving_generation
                .value(),
            2
        );
        assert_eq!(
            active_pointer(&pool).await?,
            winner.current_version.as_uuid()
        );
        assert_eq!(manifest_count(&pool).await?, 2);
        assert_eq!(release_count(&pool).await?, 2);
        let mut statuses: Vec<String> =
            sqlx::query_scalar("SELECT status FROM catalog.vector_tile_build_job")
                .fetch_all(&pool)
                .await?;
        statuses.sort_unstable();
        assert_eq!(statuses, ["promoted", "superseded"]);
        Ok(())
    })
    .await
}

/// Two edits to *different* units, started together: both must commit — they are not in conflict.
///
/// Under the old gap rule the second one lost a compare-and-swap it was not in, because the first
/// one's publication advanced *its* unit's generation too.
///
/// The proof that they serialize on the pointer rather than getting lucky is the later manifest: it
/// holds the earlier writer's new release as well as its own, which is only possible if it read the
/// pointer after the earlier one committed.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn two_edits_to_different_units_both_commit_and_advance_the_global_generation_in_order(
) -> TestResult {
    run_in_production_database("tile_two_unit_interleave", |admin| async move {
        let pool = login(&admin, PUBLISHER).await?;
        birth(&pool, "parcels", PARCELS_SNAPSHOT).await?;
        let paired = birth(&pool, "complex", COMPLEX_SNAPSHOT).await?;
        let parcels = published_unit(&paired, "parcels")?;
        let complex = published_unit(&paired, "complex")?;
        let generation_before = paired.manifest_generation.value();

        // Both observations are captured here, before either promotion runs. That is the interleaving.
        let parcels_build = validated_bake(&pool, "parcels", parcels, NEXT_SNAPSHOT).await?;
        let complex_build = validated_bake(&pool, "complex", complex, FOURTH_SNAPSHOT).await?;
        let promoter = PromoteTileLayerStatic::new(Arc::new(unit_of_work(&pool)));
        let (parcels_result, complex_result) = tokio::join!(
            promoter.execute(unit_promotion(
                "parcels",
                parcels_build,
                parcels,
                "promote-parcels"
            )),
            promoter.execute(unit_promotion(
                "complex",
                complex_build,
                complex,
                "promote-complex"
            )),
        );
        let parcels_published = parcels_result?;
        let complex_published = complex_result?;

        // Which one wins the lock is not fixed, so order the two results by what the database
        // decided instead of assuming it.
        let (earlier, later) = if parcels_published.manifest_generation.value()
            < complex_published.manifest_generation.value()
        {
            (&parcels_published, &complex_published)
        } else {
            (&complex_published, &parcels_published)
        };
        assert_eq!(earlier.manifest_generation.value(), generation_before + 1);
        assert_eq!(
            later.manifest_generation.value(),
            generation_before + 2,
            "the global generation advances twice, in order"
        );

        for manifest in [earlier, later] {
            assert_eq!(
                manifest.publication_units.len(),
                2,
                "each manifest selects both units exactly once"
            );
        }
        // The later writer carried the earlier writer's *new* release, not the one it observed.
        assert_ne!(
            published_unit(later, "parcels")?.active_release_id,
            parcels.active_release_id
        );
        assert_ne!(
            published_unit(later, "complex")?.active_release_id,
            complex.active_release_id
        );
        // The earlier writer switched exactly one unit and carried the other unchanged.
        let earlier_switched = [
            published_unit(earlier, "parcels")?.active_release_id != parcels.active_release_id,
            published_unit(earlier, "complex")?.active_release_id != complex.active_release_id,
        ];
        assert_eq!(
            earlier_switched.iter().filter(|changed| **changed).count(),
            1,
            "the earlier manifest changes one unit and carries the other"
        );

        assert_eq!(
            active_pointer(&pool).await?,
            later.current_version.as_uuid()
        );
        let units = sqlx::query(
            "SELECT unit_key, active_release_id, serving_generation
             FROM catalog.vector_tile_publication_unit
             ORDER BY unit_key",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(units.len(), 2);
        for row in &units {
            assert_eq!(
                row.try_get::<i64, _>("serving_generation")?,
                2,
                "{} was switched exactly once",
                row.try_get::<String, _>("unit_key")?
            );
        }
        Ok(())
    })
    .await
}

/// A unit that has never published cannot be silently dropped from the manifest.
///
/// The gate would refuse the assembled manifest as incomplete; the transaction names the unit
/// instead, so the operator learns which one is missing rather than that a count did not match.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_unpublished_neighbour_refuses_the_publication_by_name() -> TestResult {
    run_in_production_database("tile_incomplete_manifest", |admin| async move {
        let pool = login(&admin, PUBLISHER).await?;
        seed_publication_unit(&pool, "complex").await?;

        let error = unit_of_work(&pool)
            .register_lakehouse_tile_unit(birth_command(
                "parcels",
                PARCELS_SNAPSHOT,
                "birth-parcels",
            )?)
            .await
            .expect_err("a manifest that drops a publication unit is not a complete publication");
        assert!(
            matches!(
                &error,
                CatalogError::InvalidVectorTileRuntimeManifest(message)
                    if message.contains("publication unit complex has no carried selection")
            ),
            "got: {error:?}"
        );

        assert_eq!(manifest_count(&pool).await?, 0);
        assert_eq!(release_count(&pool).await?, 0);
        Ok(())
    })
    .await
}

/// A promotion naming a unit nobody registered is refused rather than creating one.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_unknown_publication_unit_is_refused() -> TestResult {
    run_in_production_database("tile_unknown_unit", |admin| async move {
        let pool = login(&admin, PUBLISHER).await?;
        let born = birth(&pool, "complex", FIRST_SNAPSHOT).await?;
        let input = published_unit(&born, "complex")?;
        let build_job_id = validated_bake(&pool, "complex", input, COMPLEX_SNAPSHOT).await?;

        let error = PromoteTileLayerStatic::new(Arc::new(unit_of_work(&pool)))
            .execute(unit_promotion(
                "parcels",
                build_job_id,
                input,
                "promote-unknown",
            ))
            .await
            .expect_err("publication units are registered, not created by a promotion");
        assert!(
            matches!(
                &error,
                CatalogError::InvalidVectorTileRuntimeManifest(message)
                    if message.contains("publication unit parcels does not exist")
            ),
            "got: {error:?}"
        );
        assert_eq!(release_count(&pool).await?, 1);
        Ok(())
    })
    .await
}

/// A registration the gate refuses writes nothing at all — not a partial anything.
///
/// The gate is the last step: by then the transaction has written the unit, its revision, two file
/// assets, the release and its layer, the manifest and the ledger claim. All of it has to disappear
/// together, which is the property the transaction exists for.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_registration_the_gate_refuses_leaves_no_partial_state() -> TestResult {
    run_in_production_database("tile_refused_registration", |admin| async move {
        let pool = login(&admin, PUBLISHER).await?;
        let published = birth(&pool, "parcels", PARCELS_SNAPSHOT).await?;
        let assets_before = file_asset_count(&pool).await?;
        let ledger_before = ledger_row_count(&pool).await?;

        // The right filename outside the release root: only the gate compares the whole key.
        let mut command = birth_command("complex", COMPLEX_SNAPSHOT, "birth-complex")?;
        command.artifact.object_key = format!(
            "staging/{}.pmtiles",
            static_release_martin_source_id("complex", command.artifact.release_id)
        );
        let error = unit_of_work(&pool)
            .register_lakehouse_tile_unit(command)
            .await
            .expect_err("a release outside the release root cannot be published");
        assert!(
            matches!(
                &error,
                CatalogError::InvalidVectorTileRuntimeManifest(message)
                    if message.contains("non-release-addressed")
            ),
            "got: {error:?}"
        );

        assert_eq!(
            active_pointer(&pool).await?,
            published.current_version.as_uuid()
        );
        assert_eq!(manifest_count(&pool).await?, 1);
        assert_eq!(release_count(&pool).await?, 1);
        assert_eq!(file_asset_count(&pool).await?, assets_before);
        assert_eq!(ledger_row_count(&pool).await?, ledger_before);
        let (units, manifest_units, revisions): (i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM catalog.vector_tile_publication_unit),
                    (SELECT count(*) FROM catalog.vector_tile_runtime_manifest_unit),
                    (SELECT count(*) FROM catalog.publication_revision)",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!((units, manifest_units, revisions), (1, 1, 1));
        Ok(())
    })
    .await
}

/// Fixed operator identity. Inside the request fingerprint, so it must not vary per call.
const OPERATOR_STAFF_ID: Uuid = Uuid::from_u128(0x019d_2b87_3fd1_7e3a_8d88_0b72_c874_3777);

/// Lakehouse snapshots (synthetic).
const FIRST_SNAPSHOT: &str = "841361364657368622";
const PARCELS_SNAPSHOT: &str = "841361364657368623";
const COMPLEX_SNAPSHOT: &str = "841361364657368624";
const NEXT_SNAPSHOT: &str = "841361364657368625";
const FOURTH_SNAPSHOT: &str = "841361364657368626";

/// The Silver snapshot a bake that names one read (synthetic).
const SILVER_SNAPSHOT: &str = "synthetic-silver-2";

const TILES: &str = "https://tiles.example.test";
const ARTIFACT_SIZE: u64 = 321_987;

fn unit_of_work(pool: &PgPool) -> PgCatalogUnitOfWork {
    PgCatalogUnitOfWork::new(pool.clone())
}

fn published_unit<'manifest>(
    manifest: &'manifest VectorTileRuntimeManifest,
    unit_key: &str,
) -> TestResult<&'manifest PublicationUnit> {
    manifest
        .publication_units
        .get(unit_key)
        .ok_or_else(|| format!("{unit_key} is missing from the published manifest").into())
}

/// The registration of `unit_key` with a first release baked from `snapshot`.
///
/// The release id is new on every call and inside the request fingerprint: a test that retries one
/// request sends a clone of the command.
fn birth_command(
    unit_key: &str,
    snapshot: &str,
    key: &str,
) -> TestResult<RegisterLakehouseTileUnitCommand> {
    let release_id = VectorTileReleaseId::new(Uuid::now_v7());
    let source_id = static_release_martin_source_id(unit_key, release_id);
    Ok(RegisterLakehouseTileUnitCommand {
        unit_key: unit_key.to_owned(),
        layer_id: unit_key.to_owned(),
        layer: RuntimeTileLayer {
            source_layer: unit_key.to_owned(),
            feature_id_property: FeatureIdProperty::new("pnu".to_owned())?,
            tile_min_zoom: 14,
            tile_max_zoom: 16,
            render_min_zoom: 14,
            render_max_zoom: 22,
            feature_filter_properties: BTreeMap::from([("pnu".to_owned(), "pnu".to_owned())]),
        },
        canonical_iceberg_snapshot_id: CanonicalIcebergSnapshotId::new(snapshot.to_owned())?,
        source_record_source: format!("lakehouse:silver.{unit_key}"),
        source_object_key: format!("warehouse/silver/{unit_key}/metadata/{snapshot}.metadata.json"),
        artifact: ValidatedPmtilesArtifact {
            release_id,
            file_asset_id: FileAssetId::new(Uuid::now_v7()),
            object_key: static_release_pmtiles_object_key(unit_key, release_id),
            tiles_url_template: RuntimeTilesUrlTemplate::new(format!(
                "{TILES}/{source_id}/{{z}}/{{x}}/{{y}}"
            ))?,
            checksum: PmtilesChecksum::new("e".repeat(64))?,
            size_bytes: 4096,
        },
        evidence: BuildEvidenceDigest::new("f".repeat(64))?,
        idempotency_key: key.to_owned(),
        operator_staff_id: StaffId::new(OPERATOR_STAFF_ID),
        bake_inputs_sha256: Some("f".repeat(64)),
    })
}

/// Publishes `unit_key` for the first time.
async fn birth(
    pool: &PgPool,
    unit_key: &str,
    snapshot: &str,
) -> TestResult<VectorTileRuntimeManifest> {
    let command = birth_command(unit_key, snapshot, &format!("birth-{unit_key}"))?;
    Ok(unit_of_work(pool)
        .register_lakehouse_tile_unit(command)
        .await?)
}

/// A bake of `unit_key` from `snapshot`. A parcels bake has to name the Silver snapshot it read.
fn bake_command(
    unit_key: &str,
    input_release_id: VectorTileReleaseId,
    snapshot: &str,
    key: &str,
) -> TestResult<StartLakehouseBakeCommand> {
    Ok(StartLakehouseBakeCommand {
        unit_key: unit_key.to_owned(),
        input_release_id,
        canonical_iceberg_snapshot_id: CanonicalIcebergSnapshotId::new(snapshot.to_owned())?,
        idempotency_key: key.to_owned(),
        operator_staff_id: StaffId::new(OPERATOR_STAFF_ID),
        silver_source: (unit_key == "parcels").then(|| LakehouseBakeSilverSource {
            source_snapshot_id: SILVER_SNAPSHOT.to_owned(),
        }),
        bake_inputs_sha256: None,
        tile_max_zoom: None,
    })
}

/// The report of a validated build, with the identities its job derives.
fn unit_result(
    unit_key: &str,
    build_job_id: VectorTileBuildJobId,
    base_url: &str,
) -> TestResult<RecordVectorTileBuildResultCommand> {
    let release_id = static_release_id_for_build(build_job_id);
    let source_id = static_release_martin_source_id(unit_key, release_id);
    Ok(RecordVectorTileBuildResultCommand {
        build_job_id,
        outcome: VectorTileBuildOutcome::Validated {
            evidence: BuildEvidenceDigest::new("d".repeat(64))?,
            artifact: ValidatedPmtilesArtifact {
                release_id,
                file_asset_id: static_file_asset_id_for_build(build_job_id),
                object_key: static_release_pmtiles_object_key(unit_key, release_id),
                tiles_url_template: RuntimeTilesUrlTemplate::new(format!(
                    "{base_url}/{source_id}/{{z}}/{{x}}/{{y}}"
                ))?,
                checksum: PmtilesChecksum::new("c".repeat(64))?,
                size_bytes: ARTIFACT_SIZE,
            },
        },
        operator_staff_id: StaffId::new(OPERATOR_STAFF_ID),
    })
}

fn unit_promotion(
    unit_key: &str,
    build_job_id: VectorTileBuildJobId,
    input: &PublicationUnit,
    key: &str,
) -> PromoteTileLayerStaticCommand {
    PromoteTileLayerStaticCommand {
        unit_key: unit_key.to_owned(),
        build_job_id,
        expected_active_release_id: input.active_release_id,
        expected_serving_generation: input.serving_generation,
        idempotency_key: key.to_owned(),
        operator_staff_id: StaffId::new(OPERATOR_STAFF_ID),
    }
}

/// A bake of `snapshot` over `input`, validated and waiting for its promotion.
async fn validated_bake(
    pool: &PgPool,
    unit_key: &str,
    input: &PublicationUnit,
    snapshot: &str,
) -> TestResult<VectorTileBuildJobId> {
    let lifecycle = VectorTileBuildLifecycle::new(Arc::new(unit_of_work(pool)));
    let build_job_id = lifecycle
        .start_lakehouse_bake(bake_command(
            unit_key,
            input.active_release_id,
            snapshot,
            &format!("bake-{snapshot}"),
        )?)
        .await?;
    lifecycle
        .record_result(unit_result(unit_key, build_job_id, TILES)?)
        .await?;
    Ok(build_job_id)
}

/// Replaces `input` with a release baked from `snapshot`.
async fn bake(
    pool: &PgPool,
    unit_key: &str,
    input: &PublicationUnit,
    snapshot: &str,
) -> TestResult<VectorTileRuntimeManifest> {
    let build_job_id = validated_bake(pool, unit_key, input, snapshot).await?;
    Ok(PromoteTileLayerStatic::new(Arc::new(unit_of_work(pool)))
        .execute(unit_promotion(
            unit_key,
            build_job_id,
            input,
            &format!("promote-{snapshot}"),
        ))
        .await?)
}

/// A revision of `unit_key` over `snapshot`, which a release is bound to by foreign key.
async fn seed_data_revision(
    pool: &PgPool,
    unit_key: &str,
    snapshot: &str,
    source_record_id: Uuid,
) -> TestResult<Uuid> {
    let revision_id = Uuid::new_v4();
    // `catalog.publication_revision` guards INSERT, not only UPDATE and DELETE, because the runtime
    // grant hands every `catalog` table an INSERT.
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT set_config('foundation.temporal_publisher', 'on', true)")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO catalog.publication_revision
         (id, publication_unit_id, canonical_iceberg_snapshot_id, source_record_id)
         SELECT $1, id, $3, $4 FROM catalog.vector_tile_publication_unit WHERE unit_key = $2",
    )
    .bind(revision_id)
    .bind(unit_key)
    .bind(snapshot)
    .bind(source_record_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(revision_id)
}

/// A unit row with no release: what a half-finished registration would leave.
async fn seed_publication_unit(pool: &PgPool, unit_key: &str) -> TestResult<Uuid> {
    let unit_id = Uuid::new_v4();
    sqlx::query("INSERT INTO catalog.vector_tile_publication_unit (id, unit_key) VALUES ($1, $2)")
        .bind(unit_id)
        .bind(unit_key)
        .execute(pool)
        .await?;
    Ok(unit_id)
}

async fn active_pointer(pool: &PgPool) -> TestResult<Uuid> {
    Ok(sqlx::query_scalar(
        "SELECT manifest_id FROM catalog.vector_tile_runtime_manifest_pointer WHERE singleton",
    )
    .fetch_one(pool)
    .await?)
}

async fn manifest_count(pool: &PgPool) -> TestResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM catalog.vector_tile_runtime_manifest")
            .fetch_one(pool)
            .await?,
    )
}

async fn release_count(pool: &PgPool) -> TestResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM catalog.vector_tile_release")
            .fetch_one(pool)
            .await?,
    )
}

async fn file_asset_count(pool: &PgPool) -> TestResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM catalog.file_asset")
            .fetch_one(pool)
            .await?,
    )
}

/// A manifest row with no units, only to satisfy the ledger's deferred foreign key.
async fn seed_bare_manifest(pool: &PgPool) -> TestResult<Uuid> {
    let manifest_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO catalog.vector_tile_runtime_manifest (id, manifest_generation)
         SELECT $1, coalesce(max(manifest_generation), 0) + 1
         FROM catalog.vector_tile_runtime_manifest",
    )
    .bind(manifest_id)
    .execute(pool)
    .await?;
    Ok(manifest_id)
}

async fn ledger_row_count(pool: &PgPool) -> TestResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM catalog.catalog_mutation_idempotency")
            .fetch_one(pool)
            .await?,
    )
}
