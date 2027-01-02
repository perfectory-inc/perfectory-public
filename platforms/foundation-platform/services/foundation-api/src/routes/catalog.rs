//! The map edits, and the catalog's document.
//!
//! The document carries more than these routes: the edge serves parcels, buildings and tiles as files this platform
//! writes, and their shapes are published here for whoever reads them.

use std::time::Duration;

use axum::extract::State;
use foundation_contracts::catalog::{
    BuildingResponse, IndustrialComplexDevelopmentStageValue, IndustrialComplexKindValue,
    IndustrialComplexLotSalesStatusValue, ParcelCharacteristicResponse, ParcelForestLedgerResponse,
    ParcelLandRightResponse, ParcelPriceResponse, ParcelResponse, ParcelTransferEventResponse,
    ParcelYearPriceResponse, ParcelZoningResponse, UnitOfficialPriceResponse, UnitResponse,
    VectorTilePublicationUnitResponse, VectorTileRuntimeLayerResponse,
    VectorTileRuntimeLineageResponse, VectorTileRuntimeManifestResponse,
    VectorTileRuntimeSourceResponse, VectorTileStaticPmtilesResponse,
};
use service_shell::{routes, Api, At, Json};
use utoipa::OpenApi;

use super::door;
use crate::state::AppState;

mod map_edits;

/// A map edit waits on the edit store, which is given ten seconds and two to be reached.
const ASKS_THE_EDIT_STORE: Duration = Duration::from_secs(15);

pub(super) fn api() -> Api<AppState> {
    Api::new()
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
