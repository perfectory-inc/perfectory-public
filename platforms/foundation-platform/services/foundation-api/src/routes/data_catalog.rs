//! Finding data, what it is like now, running a lane once, and the audit record.
//!
//! No fact lives in a catalog store of its own: a dataset is a node of the pipeline graph, its columns are its Iceberg
//! table's contract, and a lane's runs and their checks are Dagster's own screen.

use axum::middleware::from_fn;
use foundation_http_validators::validate;
use service_shell::{routes, Api, At};
use utoipa::OpenApi;

use super::door;
use crate::state::AppState;

mod audit;
mod data_status;
mod entities;
mod lanes;

pub(super) fn api() -> Api<AppState> {
    // It changes with a release alone: a browser keeps it and asks only whether it is still the one.
    let (schemas, paths, graph) = routes!(entities::pipeline_graph);
    Api::new()
        .route(
            door::any_staff(),
            (schemas, paths, graph.layer(from_fn(validate))),
        )
        .route(door::data(), routes!(entities::search))
        .route(door::data(), routes!(entities::entity))
        .route(door::data(), routes!(data_status::data_status))
        .route(door::data(), routes!(lanes::lanes))
        .route(door::run_lane(), routes!(lanes::run_now))
        .route(door::audit(), routes!(audit::audit_events))
        .route(door::audit(), routes!(audit::export_audit_events))
        .route(door::audit(), routes!(audit::audit_import_status))
}

#[derive(OpenApi)]
#[openapi(info(
    title = "Foundation Platform staff data catalog API",
    version = "1.0.0",
    description = "Find data and read its description, columns and one step of lineage either way; read what each source's data is like now; list the AWS lanes and run one once now; read the audit chain."
))]
struct Document;

/// The deterministic `OpenAPI` document of the staff data catalog API.
#[must_use]
pub fn data_catalog_openapi_document() -> utoipa::openapi::OpenApi {
    Document::openapi().merge_from(api().openapi(At::Console))
}
