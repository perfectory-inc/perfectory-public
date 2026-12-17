//! Staff routes that read the data catalog (root ADR-0117, ADR-0119, ADR-0609).
//!
//! No fact lives in a catalog store of its own (root ADR-0609 §1): a dataset is a node of the
//! pipeline graph, its columns are its Iceberg table's current schema, and a lane's runs and
//! their checks are Dagster's own screen. Every route is staff-only and authorized by the Identity
//! Platform. Foundation asks fixed questions and returns its own types, so the console depends on
//! none of those stores.

use std::sync::Arc;

use axum::{
    routing::{get, post},
    Router,
};
use foundation_contracts::data_catalog::{
    AuditDigestView, AuditEventPage, AuditEventView, AuditImportSource, AuditImportStatusPage,
    AwsLane, AwsLanes, DataCatalogEntity, DataCatalogEntityKind, DataCatalogField,
    DataCatalogNeighbourhood, DataCatalogSearchPage, RunNowRecorded, RunNowRequest,
};
use foundation_contracts::error::{ApiErrorResponse, InternalApiErrorResponse};
use lakehouse_infrastructure::{IcebergRestCatalog, LakehouseCatalogConfig};
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};

use super::api_error::ApiError;
use crate::state::AppState;

/// The lakehouse catalog the staff routes read table metadata from, with the reader's settings: the
/// read-only token (root ADR-0247), as the operations map reads it. The API is a service, not a lane:
/// it holds no Lakekeeper client, and its token is its identity. A lane opens its catalog through
/// `foundation_publisher_core::lakehouse_catalog::CatalogSettings::rest_catalog`, which this service
/// does not compile in (its build stage copies none of that crate's contracts); reading Lakekeeper
/// needs the service's own principal first (cleanup ledger, 2026-12-11).
///
/// # Errors
/// Says the catalog is not configured, or why its client could not be built.
#[allow(
    clippy::disallowed_methods,
    reason = "the API's own read-only token is its identity; it is no lane and holds no client"
)]
fn metadata_catalog() -> Result<IcebergRestCatalog, String> {
    let config = LakehouseCatalogConfig::reader_from_env()
        .map_err(|_| "the lakehouse catalog is not configured".to_owned())?;
    IcebergRestCatalog::new(config).map_err(|error| error.to_string())
}

mod audit;
mod entities;
mod lanes;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Foundation Platform staff data catalog API",
        version = "1.0.0",
        description = "Find data and read its description, columns and one step of lineage either way (root ADR-0117, ADR-0119); list the AWS lanes and run one once now (root ADR-0282); read the audit chain (root ADR-0569)."
    ),
    paths(
        entities::search,
        entities::entity,
        lanes::lanes,
        lanes::run_now,
        audit::audit_events,
        audit::export_audit_events,
        audit::audit_import_status
    ),
    components(schemas(
        DataCatalogEntity,
        DataCatalogEntityKind,
        DataCatalogField,
        DataCatalogNeighbourhood,
        DataCatalogSearchPage,
        AwsLanes,
        AwsLane,
        RunNowRequest,
        RunNowRecorded,
        AuditEventPage,
        AuditEventView,
        AuditImportStatusPage,
        AuditImportSource,
        AuditDigestView,
        ApiErrorResponse,
        InternalApiErrorResponse,
    )),
    modifiers(&DataCatalogSecurity),
    security(("data_catalog_staff_bearer" = []))
)]
struct DataCatalogApiDoc;

/// The deterministic `OpenAPI` document of the staff data catalog API.
#[must_use]
pub fn data_catalog_openapi_document() -> utoipa::openapi::OpenApi {
    DataCatalogApiDoc::openapi()
}

struct DataCatalogSecurity;

impl Modify for DataCatalogSecurity {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        openapi
            .components
            .get_or_insert_default()
            .add_security_scheme(
                "data_catalog_staff_bearer",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .description(Some("Authorized Foundation Platform staff identity"))
                        .build(),
                ),
            );
    }
}

pub(super) fn routes(state: &Arc<AppState>) -> Router<Arc<AppState>> {
    let read = super::STAFF_METADATA_READ;
    Router::new()
        .route(
            "/data-catalog/v1/search",
            super::protected_route(get(entities::search), state, read, None),
        )
        .route(
            "/data-catalog/v1/entity",
            super::protected_route(get(entities::entity), state, read, None),
        )
        .route(
            "/data-catalog/v1/lanes",
            super::protected_route(get(lanes::lanes), state, read, None),
        )
        .route(
            "/data-catalog/v1/lanes/{lane_id}/run-now",
            super::protected_route(
                post(lanes::run_now),
                state,
                super::STAFF_JOBS_OPERATE,
                Some("lane_id"),
            ),
        )
        // The audit chain (root ADR-0569 §7).
        .route(
            "/data-catalog/v1/audit/events",
            super::protected_route(
                get(audit::audit_events),
                state,
                super::STAFF_AUDIT_READ,
                None,
            ),
        )
        .route(
            "/data-catalog/v1/audit/events/export",
            super::protected_route(
                get(audit::export_audit_events),
                state,
                super::STAFF_AUDIT_READ,
                None,
            ),
        )
        .route(
            "/data-catalog/v1/audit/import-status",
            super::protected_route(
                get(audit::audit_import_status),
                state,
                super::STAFF_AUDIT_READ,
                None,
            ),
        )
}
