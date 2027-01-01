//! `PgCatalogUnitOfWork` — each Catalog mutation is one sqlx transaction: an early return drops it, which rolls back.

use async_trait::async_trait;
use catalog_application::ports::{
    CatalogUnitOfWork, PromoteTileLayerStaticCommand, RecordVectorTileBuildResultCommand,
    RegisterLakehouseTileUnitCommand, StartLakehouseBakeCommand,
    StartStaticReleaseReaddressCommand, UpsertIndustrialComplexCommand,
    UpsertIndustrialComplexEffect, UpsertIndustrialComplexOutcome,
};
use catalog_domain::{
    static_file_asset_id_for_build, static_release_id_for_build, static_release_martin_source_id,
    static_release_pmtiles_object_key, validate_build_promotion, validate_build_result_report,
    BuildEvidenceDigest, CatalogError, CatalogMutationKind, IndustrialComplex,
    IndustrialComplexDevelopmentStage, IndustrialComplexLotSalesStatus, IndustrialComplexStatus,
    RequestFingerprint, RuntimeTileLayer, VectorTileBuildKind, VectorTileBuildOutcome,
    VectorTileBuildPromotionInput, VectorTileBuildPromotionVerdict, VectorTileBuildStatus,
    VectorTileRuntimeManifest, CATALOG_MUTATION_FINGERPRINT_SCHEMA_VERSION,
};
use chrono::Utc;
use foundation_shared_kernel::ids::{
    ComplexId, StaffId, VectorTileBuildJobId, VectorTileReleaseId, VectorTileRuntimeManifestId,
};
use foundation_shared_kernel::vector_tile_manifest::vector_tile_runtime_manifest_object_key;
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

use crate::row_map::{
    is_unique_violation_code, map_sqlx, row_to_complex, u64_to_i64, INDUSTRIAL_COMPLEX_COLUMNS,
};
use crate::sqlx_repository::load_vector_tile_runtime_manifest_by_id;

mod industrial_complex_upsert;
mod lakehouse_bake;
mod lakehouse_unit_birth;
pub use lakehouse_unit_birth::RELEASE_IS_LAKEHOUSE_MADE_SQL;
mod mutation_claim;
mod readdress;
mod runtime_manifest;
mod static_release;

use industrial_complex_upsert::upsert_industrial_complexes_by_official_code;
use mutation_claim::{
    claim_build_key_tx, claim_manifest_mutation_key_tx, ensure_recorded_artifact_matches,
    validate_build_artifact_identity,
};
use runtime_manifest::{
    advance_serving_generation, carried_release_ids, current_manifest_selections_tx,
    find_publication_unit, insert_manifest_units_tx, insert_release_layers_tx,
    lock_publication_units_tx, lock_release_rows_tx, lock_runtime_manifest_pointer_tx,
    map_runtime_manifest_gate_error, observed_serving_generation, serving_state_conflict,
    CarriedSelection, LockedPublicationUnit, ManifestUnitSelection,
};
use static_release::{
    invalid_runtime, lock_validated_build_tx, mark_superseded_build_tx, publish_static_release_tx,
    set_lock_timeout_tx, MutationClaim, StaticPromotionPlan,
};

/// `PostgreSQL` implementation of Catalog mutation unit-of-work ports.
pub struct PgCatalogUnitOfWork {
    pool: PgPool,
}

impl PgCatalogUnitOfWork {
    /// Creates a unit-of-work backed by the given `PostgreSQL` pool.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Registers a unit whose first release is a lakehouse bake, with that release and a complete
    /// runtime manifest, in one transaction.
    ///
    /// # Errors
    ///
    /// Refuses a unit key that already exists and anything the promotion gate refuses; a retried
    /// key answers with the manifest the first call published.
    pub async fn register_lakehouse_tile_unit(
        &self,
        command: RegisterLakehouseTileUnitCommand,
    ) -> Result<VectorTileRuntimeManifest, CatalogError> {
        lakehouse_unit_birth::register(&self.pool, command).await
    }
}

#[async_trait]
impl CatalogUnitOfWork for PgCatalogUnitOfWork {
    async fn upsert_complexes_by_official_code(
        &self,
        commands: &[UpsertIndustrialComplexCommand],
    ) -> Result<Vec<UpsertIndustrialComplexOutcome>, CatalogError> {
        upsert_industrial_complexes_by_official_code(&self.pool, commands).await
    }

    async fn promote_vector_tile_runtime_manifest(
        &self,
        expected_manifest_id: Option<Uuid>,
        next_manifest_id: Uuid,
    ) -> Result<u64, CatalogError> {
        let generation: i64 =
            sqlx::query_scalar("SELECT catalog.promote_vector_tile_runtime_manifest($1, $2)")
                .bind(expected_manifest_id)
                .bind(next_manifest_id)
                .fetch_one(&self.pool)
                .await
                .map_err(map_runtime_manifest_gate_error)?;
        u64::try_from(generation).map_err(|error| {
            CatalogError::InvalidVectorTileRuntimeManifest(format!(
                "promoted runtime manifest generation is invalid: {error}"
            ))
        })
    }

    async fn start_static_release_readdress(
        &self,
        command: StartStaticReleaseReaddressCommand,
    ) -> Result<VectorTileBuildJobId, CatalogError> {
        readdress::start(&self.pool, command).await
    }

    async fn start_lakehouse_bake(
        &self,
        command: StartLakehouseBakeCommand,
    ) -> Result<VectorTileBuildJobId, CatalogError> {
        lakehouse_bake::start(&self.pool, command).await
    }

    async fn record_vector_tile_build_result(
        &self,
        command: RecordVectorTileBuildResultCommand,
    ) -> Result<(), CatalogError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let row = sqlx::query(
            "SELECT build.status, build.frozen_source_snapshot_id, unit.unit_key,
                    build.result_release_id, build.result_pmtiles_file_asset_id,
                    build.result_pmtiles_object_key, build.result_tiles_url_template,
                    build.result_pmtiles_sha256, build.result_pmtiles_bytes,
                    build.result_evidence_sha256, build.result_recorded_by_staff_id,
                    build.failure_reason
             FROM catalog.vector_tile_build_job AS build
             JOIN catalog.vector_tile_publication_unit AS unit
               ON unit.id = build.publication_unit_id
             WHERE build.id = $1
             FOR UPDATE OF build",
        )
        .bind(command.build_job_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| {
            invalid_runtime(format!(
                "vector tile build job {} does not exist",
                command.build_job_id
            ))
        })?;

        let status = VectorTileBuildStatus::try_from(
            row.try_get::<String, _>("status")
                .map_err(map_sqlx)?
                .as_str(),
        )
        .map_err(invalid_runtime)?;
        validate_build_result_report(status, &command.outcome).map_err(invalid_runtime)?;

        match &command.outcome {
            VectorTileBuildOutcome::Validated { evidence, artifact } => {
                let unit_key: String = row.try_get("unit_key").map_err(map_sqlx)?;
                validate_build_artifact_identity(&unit_key, command.build_job_id, artifact)?;
                if status == VectorTileBuildStatus::Validated {
                    ensure_recorded_artifact_matches(
                        &row,
                        evidence,
                        artifact,
                        command.operator_staff_id,
                    )?;
                    tx.commit().await.map_err(map_sqlx)?;
                    return Ok(());
                }
                let size_bytes = u64_to_i64(artifact.size_bytes)?;
                sqlx::query(
                    "UPDATE catalog.vector_tile_build_job
                     SET status = 'validated',
                         result_snapshot_id = frozen_source_snapshot_id,
                         result_evidence_sha256 = $2,
                         result_release_id = $3,
                         result_pmtiles_file_asset_id = $4,
                         result_pmtiles_object_key = $5,
                         result_tiles_url_template = $6,
                         result_pmtiles_sha256 = $7,
                         result_pmtiles_bytes = $8,
                         result_recorded_by_staff_id = $9,
                         failure_reason = NULL,
                         updated_at = now()
                     WHERE id = $1",
                )
                .bind(command.build_job_id.as_uuid())
                .bind(evidence.as_str())
                .bind(artifact.release_id.as_uuid())
                .bind(artifact.file_asset_id.as_uuid())
                .bind(&artifact.object_key)
                .bind(artifact.tiles_url_template.as_str())
                .bind(artifact.checksum.as_str())
                .bind(size_bytes)
                .bind(command.operator_staff_id.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx)?;
            }
            VectorTileBuildOutcome::Failed(reason) => {
                sqlx::query(
                    "UPDATE catalog.vector_tile_build_job
                     SET status = 'failed', failure_reason = $2,
                         result_recorded_by_staff_id = $3, updated_at = now()
                     WHERE id = $1",
                )
                .bind(command.build_job_id.as_uuid())
                .bind(reason)
                .bind(command.operator_staff_id.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx)?;
            }
        }

        tx.commit().await.map_err(map_sqlx)?;
        Ok(())
    }

    async fn promote_tile_layer_static(
        &self,
        command: PromoteTileLayerStaticCommand,
    ) -> Result<VectorTileRuntimeManifest, CatalogError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        set_lock_timeout_tx(&mut tx).await?;
        // The manifest's id is made first because the ledger claim records it; the deferred foreign key
        // makes that order legal. The fixed order is ledger -> pointer -> publication unit -> release:
        // the pointer lock is table-level, so a replay that took it first would queue behind an
        // unrelated publication only to find it has nothing to do.
        let manifest_id = Uuid::now_v7();
        match claim_manifest_mutation_key_tx(
            &mut tx,
            &command.idempotency_key,
            CatalogMutationKind::PromoteTileLayerStatic,
            &command.request_fingerprint(),
            manifest_id,
            command.operator_staff_id,
        )
        .await?
        {
            MutationClaim::Replay(recorded_manifest_id) => {
                let manifest =
                    load_vector_tile_runtime_manifest_by_id(&mut tx, recorded_manifest_id)
                        .await?
                        .ok_or_else(|| {
                            CatalogError::Infrastructure(format!(
                                "static promotion ledger key {} records absent manifest {}",
                                command.idempotency_key, recorded_manifest_id
                            ))
                        })?;
                tx.commit().await.map_err(map_sqlx)?;
                return Ok(manifest);
            }
            MutationClaim::Claimed => {}
        }

        let current_manifest_id = lock_runtime_manifest_pointer_tx(&mut tx).await?;
        let units = lock_publication_units_tx(&mut tx).await?;
        let carried = current_manifest_selections_tx(&mut tx, current_manifest_id).await?;
        let target = find_publication_unit(&units, &command.unit_key)?;
        let build = lock_validated_build_tx(&mut tx, command.build_job_id, target.id).await?;

        if build.input_serving_generation
            != Some(u64_to_i64(command.expected_serving_generation.value())?)
        {
            return Err(invalid_runtime(
                "a promotion must use the serving generation its build captured at start",
            ));
        }

        if mark_superseded_build_tx(&mut tx, target, &build, &command).await? {
            tx.commit().await.map_err(map_sqlx)?;
            return Err(invalid_runtime(format!(
                "build {} was superseded because its input release is no longer active",
                command.build_job_id
            )));
        }

        let manifest = publish_static_release_tx(
            &mut tx,
            StaticPromotionPlan {
                current_manifest_id,
                manifest_id,
                units: &units,
                carried: &carried,
                target,
                build: &build,
                command: &command,
            },
        )
        .await?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(manifest)
    }
}

#[cfg(test)]
mod tests {
    use super::industrial_complex_upsert::map_industrial_complex_unique_violation;
    use super::CatalogError;

    /// Re-registering an archived complex's code derives its id again and hits the key.
    #[test]
    fn primary_key_violation_maps_to_conflict() {
        let error =
            map_industrial_complex_unique_violation(Some("industrial_complex_pkey"), "IC-001");

        assert!(matches!(
            error,
            CatalogError::ComplexOfficialCodeConflict(code) if code == "IC-001"
        ));
    }

    #[test]
    fn active_official_code_unique_violation_maps_to_conflict() {
        let error = map_industrial_complex_unique_violation(
            Some("industrial_complex_active_official_code_idx"),
            "IC-001",
        );

        assert!(matches!(
            error,
            CatalogError::ComplexOfficialCodeConflict(code) if code == "IC-001"
        ));
    }
}
