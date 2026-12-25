//! The record of staff rights, as the platform's audit chain takes it: rows the chain's reader asks for by their time.

use std::sync::Arc;

use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::staff::bearer_credential;
use crate::error::{ApiError, ApiErrorResponse};
use crate::staff_accounts::StaffAuditEvent;
use crate::state::AppState;

/// From when on.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StaffAuditQuery {
    /// Rows of this moment and after it, the oldest first.
    since: DateTime<Utc>,
}

/// Rows of the record, the oldest first. A whole page is followed by another from its last row's time on.
#[derive(Serialize, ToSchema)]
pub struct StaffAuditEvents {
    items: Vec<StaffAuditEvent>,
    /// Whether there are rows after these.
    more: bool,
}

#[utoipa::path(
    get,
    path = "/identity/v1/staff-audit-events",
    params(StaffAuditQuery),
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "Rows of the record. Its one reader is the audit chain's importer, by its own secret", body = StaffAuditEvents),
        (status = 400, description = "No moment", body = ApiErrorResponse),
        (status = 401, description = "Not the chain's importer", body = ApiErrorResponse),
        (status = 500, description = "Opaque internal failure", body = ApiErrorResponse)
    )
)]
pub async fn since(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<StaffAuditQuery>, QueryRejection>,
) -> Result<Json<StaffAuditEvents>, ApiError> {
    if !state
        .audit_reader
        .admits(&bearer_credential(&headers)?.into_inner())
    {
        return Err(ApiError::Unauthorized);
    }
    let Query(query) = query.map_err(|_| ApiError::BadRequest)?;
    let (items, more) = state
        .staff_accounts
        .told_since(query.since)
        .await
        .map_err(|error| ApiError::internal("staff_audit_events", &error))?;
    Ok(Json(StaffAuditEvents { items, more }))
}
