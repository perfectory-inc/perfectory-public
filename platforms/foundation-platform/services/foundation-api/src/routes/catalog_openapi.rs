//! Deterministic `OpenAPI` document for the published Catalog v1 surface.

use foundation_contracts::catalog::{
    BuildingResponse, IndustrialComplexDevelopmentStageValue, IndustrialComplexGoldPointerResponse,
    IndustrialComplexKindValue, IndustrialComplexListResponse,
    IndustrialComplexLotSalesStatusValue, IndustrialComplexResponse,
    IndustrialComplexSidoFacetEntry, IndustrialComplexStatusValue, ManufacturerResponse,
    MapEditRequest, MapEditResponse, ParcelCharacteristicResponse, ParcelForestLedgerResponse,
    ParcelLandRightResponse, ParcelPriceResponse, ParcelResponse, ParcelTransferEventResponse,
    ParcelZoningResponse, UnitOfficialPriceResponse, UnitResponse,
    VectorTileDynamicPostgisResponse, VectorTilePublicationUnitResponse,
    VectorTileRuntimeLayerResponse, VectorTileRuntimeLineageResponse,
    VectorTileRuntimeManifestResponse, VectorTileRuntimeSourceResponse,
    VectorTileStaticPmtilesResponse,
};
use utoipa::openapi::info::LicenseBuilder;
use utoipa::openapi::security::{Http, HttpAuthScheme, SecurityScheme};
use utoipa::openapi::OpenApi;
use utoipa::{Modify, OpenApi as OpenApiDerive};

use super::{HealthResponse, ReadinessResponse};

#[derive(OpenApiDerive)]
#[openapi(
    info(
        title = "Foundation Platform Catalog API",
        version = "1.0.0",
        description = "Versioned canonical Catalog, parcel, building, and spatial artifact API.",
        contact(name = "Perfectory", email = "engineering@perfectory.invalid")
    ),
    paths(
        super::health,
        super::ready,
        super::catalog::get_complex,
        super::catalog::complex_search::list_complexes,
        super::catalog::map_edits::append_map_edit
    ),
    components(schemas(
        // The industrial-complex value lists, so a consumer generates them from this document.
        IndustrialComplexKindValue,
        IndustrialComplexStatusValue,
        IndustrialComplexDevelopmentStageValue,
        IndustrialComplexLotSalesStatusValue,
        BuildingResponse,
        HealthResponse,
        IndustrialComplexGoldPointerResponse,
        IndustrialComplexListResponse,
        IndustrialComplexSidoFacetEntry,
        IndustrialComplexResponse,
        ManufacturerResponse,
        MapEditRequest,
        MapEditResponse,
        ParcelCharacteristicResponse,
        ParcelForestLedgerResponse,
        ParcelLandRightResponse,
        ParcelTransferEventResponse,
        ParcelResponse,
        ParcelZoningResponse,
        ParcelPriceResponse,
        ReadinessResponse,
        UnitOfficialPriceResponse,
        UnitResponse,
        VectorTileDynamicPostgisResponse,
        VectorTilePublicationUnitResponse,
        VectorTileRuntimeLayerResponse,
        VectorTileRuntimeLineageResponse,
        VectorTileRuntimeManifestResponse,
        VectorTileRuntimeSourceResponse,
        VectorTileStaticPmtilesResponse
    )),
    modifiers(&BearerSecurity, &CatalogLicense)
)]
struct CatalogApiDoc;

const PROPRIETARY_LICENSE_ID: &str = "LicenseRef-Proprietary";

struct CatalogLicense;

impl Modify for CatalogLicense {
    fn modify(&self, openapi: &mut OpenApi) {
        openapi.info.license = Some(
            LicenseBuilder::new()
                .name(PROPRIETARY_LICENSE_ID)
                .identifier(Some(PROPRIETARY_LICENSE_ID))
                .build(),
        );
    }
}

struct BearerSecurity;

impl Modify for BearerSecurity {
    fn modify(&self, openapi: &mut OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearerAuth",
                SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
            );
        }
    }
}

/// Returns the deterministic Catalog v1 `OpenAPI` model.
#[must_use]
pub fn catalog_openapi_document() -> OpenApi {
    CatalogApiDoc::openapi()
}
