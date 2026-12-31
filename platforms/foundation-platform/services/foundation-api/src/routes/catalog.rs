//! Catalog HTTP handler.
/// `GET /catalog/v1/complexes` — the paged, filtered industrial-complex collection.
pub mod complex_search;
pub mod map_edits;
use std::{collections::HashMap, sync::Arc};

use axum::extract::{Path, State};
use axum::Json;
use catalog_application::ports::CatalogRepository;
use catalog_domain::{CatalogError, IndustrialComplex};
use foundation_contracts::catalog::{
    IndustrialComplexGoldPointerResponse, IndustrialComplexResponse,
};
use foundation_shared_kernel::ids::ComplexId;
use lakehouse_domain::IndustrialComplexGoldPointer;
use lakehouse_domain::LakehouseError;
use uuid::Uuid;

use super::ApiError;

use crate::state::AppState;

#[utoipa::path(
    get,
    path = "/catalog/v1/complexes/{id}",
    operation_id = "getComplex",
    params(("id" = Uuid, Path, description = "Industrial complex id")),
    responses((status = 200, body = IndustrialComplexResponse))
)]
pub async fn get_complex(
    State(state): State<Arc<AppState>>,
    Path(id): Path<Uuid>,
) -> Result<Json<IndustrialComplexResponse>, ApiError> {
    let complex = state
        .catalog_repo
        .find_complex(ComplexId::new(id))
        .await?
        .ok_or_else(|| ApiError::NotFound(id.to_string()))?;
    let gold_pointer = state
        .industrial_complex_gold_pointer_reader
        .find_industrial_complex_gold_pointer(complex.id)
        .await?;

    Ok(Json(industrial_complex_response(complex, gold_pointer)))
}

fn industrial_complex_response(
    complex: IndustrialComplex,
    gold_pointer: Option<IndustrialComplexGoldPointer>,
) -> IndustrialComplexResponse {
    IndustrialComplexResponse {
        id: complex.id.as_uuid(),
        official_complex_code: complex.official_complex_code,
        name: complex.name,
        kind: complex.kind.wire_name().to_owned(),
        primary_bjdong_code: complex.primary_bjdong_code,
        area_m2: complex.area_m2,
        sido_code: complex.sido_code,
        sigungu_code: complex.sigungu_code,
        address_text: complex.address_text,
        management_agency_name: complex.management_agency_name,
        developer_name: complex.developer_name,
        designated_date: complex.designated_date,
        construction_start_date: complex.construction_start_date,
        completion_date: complex.completion_date,
        development_progress_percent: complex.development_progress_percent,
        lot_sales_status: complex
            .lot_sales_status
            .map(|status| status.wire_name().to_owned()),
        business_period_raw: complex.business_period_raw,
        business_period_start_month: complex.business_period_start_month,
        business_period_end_month: complex.business_period_end_month,
        designation_basis_law_raw: complex.designation_basis_law_raw,
        development_method_raw: complex.development_method_raw,
        development_purpose_raw: complex.development_purpose_raw,
        invited_industries_raw: complex.invited_industries_raw,
        development_stage: complex
            .development_stage
            .map(|stage| stage.wire_name().to_owned()),
        kind_raw: complex.kind_raw,
        status_raw: complex.status_raw,
        lot_sales_status_raw: complex.lot_sales_status_raw,
        version: complex.version,
        updated_at: complex.updated_at,
        archived_at: complex.archived_at,
        gold_pointer: gold_pointer.map(industrial_complex_gold_pointer_response),
    }
}

fn industrial_complex_list_response(
    complexes: Vec<IndustrialComplex>,
    mut gold_pointers: HashMap<ComplexId, IndustrialComplexGoldPointer>,
) -> Vec<IndustrialComplexResponse> {
    complexes
        .into_iter()
        .map(|complex| {
            let gold_pointer = gold_pointers.remove(&complex.id);
            industrial_complex_response(complex, gold_pointer)
        })
        .collect()
}

fn industrial_complex_gold_pointer_response(
    pointer: IndustrialComplexGoldPointer,
) -> IndustrialComplexGoldPointerResponse {
    IndustrialComplexGoldPointerResponse {
        current_version: pointer.current_version,
        previous_version: pointer.previous_version,
        profile_object_key: pointer.profile_object_key.as_str().to_owned(),
        profile_url_template: pointer.profile_url_template.as_str().to_owned(),
        spatial_locator_object_key: pointer
            .spatial_locator_object_key
            .as_ref()
            .map(|key| key.as_str().to_owned()),
        source_record_id: pointer.source_record_id.as_uuid(),
        source_snapshot_id: pointer.source_snapshot_id,
        iceberg_snapshot_id: pointer.iceberg_snapshot_id,
        profile_row_count: pointer.profile_row_count,
        profile_checksum_sha256: pointer.profile_checksum_sha256,
        published_at: pointer.published_at,
    }
}

impl From<CatalogError> for ApiError {
    fn from(err: CatalogError) -> Self {
        match err {
            CatalogError::ComplexNotFound(id)
            | CatalogError::ParcelNotFound(id) => Self::NotFound(id),
            CatalogError::ComplexOfficialCodeConflict(p) | CatalogError::ParcelPnuConflict(p) => {
                Self::Conflict(p)
            }
            CatalogError::ComplexAlreadyArchived(id) | CatalogError::ComplexStateConflict(id) => {
                Self::Conflict(id)
            }
            CatalogError::FileAssetObjectKeyConflict(object_key) => Self::Conflict(object_key),
            CatalogError::ComplexVersionConflict { .. } => {
                Self::Conflict("version mismatch".into())
            }
            CatalogError::VectorTileServingStateConflict {
                unit_key,
                expected,
                current,
            } => Self::Conflict(format!(
                "vector tile serving state mismatch for {unit_key}: expected {expected}, current {current}"
            )),
            // 409 for both, following the status Stripe serves `idempotency_key_in_use` and the IETF
            // Idempotency-Key draft serves a concurrent retry on. 422 would arguably fit the reuse
            // case, but `ApiError` has no 422 and inventing one for a route that does not exist yet
            // would be shaping transport for an unwritten caller.
            CatalogError::MutationIdempotencyKeyReused {
                idempotency_key,
                command_kind,
            } => Self::Conflict(format!(
                "idempotency key {idempotency_key} was already used by {command_kind} for a different request; use a new key"
            )),
            CatalogError::MutationContended { idempotency_key } => Self::Conflict(format!(
                "idempotency key {idempotency_key} is in use by another request; retry with the same key"
            )),
            CatalogError::MutationFingerprintVersionChanged {
                idempotency_key,
                recorded,
                current,
            } => Self::Conflict(format!(
                "idempotency key {idempotency_key} was recorded under request fingerprint {recorded}; this deployment computes {current}, so the two cannot be compared. Use a new key."
            )),
            CatalogError::InvalidPnu(e) => Self::BadRequest(e.to_string()),
            CatalogError::InvalidVectorTileRuntimeManifest(msg)
            | CatalogError::InvalidIndustrialComplexInput(msg) => Self::BadRequest(msg),
            CatalogError::Infrastructure(msg) => Self::Internal(msg),
        }
    }
}

impl From<LakehouseError> for ApiError {
    fn from(error: LakehouseError) -> Self {
        match error {
            LakehouseError::InvalidContract(message) => Self::BadRequest(message),
            LakehouseError::IndustrialComplexGoldPointerVersionConflict { expected, current } => {
                Self::Conflict(format!(
                    "industrial complex gold pointer version mismatch: expected_current_version={expected:?}, current={current:?}"
                ))
            }
            LakehouseError::IndustrialComplexNotFound(id) => Self::NotFound(id),
            LakehouseError::ObjectKeyConflict(object_key) => Self::Conflict(object_key),
            LakehouseError::Persistence(message)
            | LakehouseError::Upstream(message)
            | LakehouseError::RebuildRefused(message) => Self::Internal(message),
            rebuilding @ LakehouseError::InputRebuilding { .. } => {
                Self::Internal(rebuilding.to_string())
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
#[path = "catalog_tests.rs"]
mod tests;
