//! The industrial complexes and the map edits, and the catalog's document.
//!
//! The document carries more than these routes: the edge serves parcels, buildings and tiles as files this platform
//! writes, and their shapes are published here for whoever reads them.

use std::{collections::HashMap, time::Duration};

use anyhow::Error;
use axum::{extract::State, http::StatusCode};
use catalog_application::ports::CatalogRepository;
use catalog_domain::IndustrialComplex;
use foundation_contracts::catalog::{
    BuildingResponse, IndustrialComplexDevelopmentStageValue, IndustrialComplexGoldPointerResponse,
    IndustrialComplexKindValue, IndustrialComplexLotSalesStatusValue, IndustrialComplexResponse,
    ManufacturerResponse, ParcelCharacteristicResponse, ParcelForestLedgerResponse,
    ParcelLandRightResponse, ParcelPriceResponse, ParcelResponse, ParcelTransferEventResponse,
    ParcelYearPriceResponse, ParcelZoningResponse, UnitOfficialPriceResponse, UnitResponse,
    VectorTileDynamicPostgisResponse, VectorTilePublicationUnitResponse,
    VectorTileRuntimeLayerResponse, VectorTileRuntimeLineageResponse,
    VectorTileRuntimeManifestResponse, VectorTileRuntimeSourceResponse,
    VectorTileStaticPmtilesResponse,
};
use foundation_shared_kernel::ids::ComplexId;
use lakehouse_domain::IndustrialComplexGoldPointer;
use service_shell::{routes, Api, At, Json, Path, Problem};
use utoipa::OpenApi;
use uuid::Uuid;

use super::{door, Answer};
use crate::state::AppState;

pub mod complex_search;
mod map_edits;

/// A map edit waits on the edit store, which is given ten seconds and two to be reached.
const ASKS_THE_EDIT_STORE: Duration = Duration::from_secs(15);

pub(super) fn api() -> Api<AppState> {
    Api::new()
        .route(door::any_staff(), routes!(complex_search::list_complexes))
        .route(door::any_staff(), routes!(get_complex))
        .route(door::any_staff(), routes!(pipeline_graph))
        .route_within(
            ASKS_THE_EDIT_STORE,
            door::map_edit(),
            routes!(map_edits::append_map_edit),
        )
}

/// What no route names, so that a consumer generates it from this document.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Foundation Platform Catalog API",
        version = "1.0.0",
        description = "Versioned canonical Catalog, parcel, building, and spatial artifact API.",
        contact(name = "Perfectory", email = "engineering@perfectory.invalid"),
        license(name = "LicenseRef-Proprietary", identifier = "LicenseRef-Proprietary")
    ),
    components(schemas(
        IndustrialComplexKindValue,
        IndustrialComplexDevelopmentStageValue,
        IndustrialComplexLotSalesStatusValue,
        BuildingResponse,
        IndustrialComplexGoldPointerResponse,
        ManufacturerResponse,
        ParcelCharacteristicResponse,
        ParcelForestLedgerResponse,
        ParcelLandRightResponse,
        ParcelTransferEventResponse,
        ParcelResponse,
        ParcelZoningResponse,
        ParcelPriceResponse,
        ParcelYearPriceResponse,
        UnitOfficialPriceResponse,
        UnitResponse,
        VectorTileDynamicPostgisResponse,
        VectorTilePublicationUnitResponse,
        VectorTileRuntimeLayerResponse,
        VectorTileRuntimeLineageResponse,
        VectorTileRuntimeManifestResponse,
        VectorTileRuntimeSourceResponse,
        VectorTileStaticPmtilesResponse
    ))
)]
struct Document;

/// The deterministic Catalog v1 `OpenAPI` document.
#[must_use]
pub fn catalog_openapi_document() -> utoipa::openapi::OpenApi {
    Document::openapi().merge_from(api().openapi(At::Console))
}

/// The pipeline graph the release ships (`docs/catalog/pipeline-graph.v1.json`).
#[utoipa::path(
    get,
    path = "/catalog/v1/pipeline-graph",
    operation_id = "pipelineGraph",
    responses((status = 200, body = Object))
)]
async fn pipeline_graph(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(state.release.graph.clone())
}

#[utoipa::path(
    get,
    path = "/catalog/v1/complexes/{id}",
    operation_id = "getComplex",
    params(("id" = Uuid, Path, description = "Industrial complex id")),
    responses((status = 200, body = IndustrialComplexResponse))
)]
pub async fn get_complex(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Answer<Json<IndustrialComplexResponse>> {
    let complex = state
        .catalog_repo
        .find_complex(ComplexId::new(id))
        .await
        .map_err(Error::new)?
        .ok_or_else(|| {
            Problem::new(
                StatusCode::NOT_FOUND,
                "no_such_complex",
                "그런 산업단지가 없습니다.",
            )
        })?;
    let gold_pointer = state
        .industrial_complex_gold_pointer_reader
        .find_industrial_complex_gold_pointer(complex.id)
        .await
        .map_err(Error::new)?;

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

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
#[path = "catalog_tests.rs"]
mod tests;
