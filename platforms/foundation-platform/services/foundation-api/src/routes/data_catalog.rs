//! Staff routes that read the data catalog.
//!
//! No fact lives in a catalog store of its own: a dataset is a node of the
//! pipeline graph, its columns are its Iceberg table's contract, and a lane's runs and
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
    DataCatalogNeighbourhood, DataCatalogSearchPage, DataState, DataStatus, DataStatusSource,
    DataStatusStep, RunNowRecorded, RunNowRequest,
};
use foundation_contracts::error::{ApiErrorResponse, InternalApiErrorResponse};
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};

use super::api_error::ApiError;
use crate::state::AppState;

mod audit;
mod data_status;
mod entities;
mod lanes;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Foundation Platform staff data catalog API",
        version = "1.0.0",
        description = "Find data and read its description, columns and one step of lineage either way; read what each source's data is like now; list the AWS lanes and run one once now; read the audit chain."
    ),
    paths(
        entities::search,
        entities::entity,
        data_status::data_status,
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
        DataState,
        DataStatus,
        DataStatusSource,
        DataStatusStep,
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
            "/data-catalog/v1/data-status",
            super::protected_route(get(data_status::data_status), state, read, None),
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
        // The audit chain.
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
