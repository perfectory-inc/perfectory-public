//! Gongzzang-owned listing marker filter registration route.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use listing_domain::repository::ListingFilter;
use serde::Serialize;

use crate::http::problem::{problem, ProblemResponse};
use crate::listing_marker_serving::ListingMarkerServingGateway;

/// Shared state for listing marker filter registration routes.
#[derive(Clone)]
pub struct ListingMarkerFiltersState {
    /// Gongzzang marker serving gateway.
    pub serving: Arc<ListingMarkerServingGateway>,
}

/// Registered listing marker filter response.
#[derive(Debug, Serialize)]
pub struct ListingMarkerFilterResponse {
    /// Stable filter hash used by public marker routes.
    pub filter_hash: String,
}

/// `POST /map/v1/marker-filters/listing`: the body is a `ListingFilter` JSON object (the filter
/// catalog's names, as the card list's query takes them).
#[tracing::instrument(skip(state, request))]
pub async fn post_listing_marker_filter(
    State(state): State<ListingMarkerFiltersState>,
    Json(request): Json<serde_json::Value>,
) -> Result<Json<ListingMarkerFilterResponse>, ProblemResponse> {
    let normalized = ListingFilter::from_json(&request).map_err(|e| {
        problem(
            "map/listing-marker-filter-invalid",
            "listing marker filter is invalid",
            StatusCode::BAD_REQUEST,
            Some(e.to_string()),
        )
    })?;

    let registered = state
        .serving
        .register_listing_marker_filter(normalized)
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "listing marker filter registration failed");
            problem(
                "map/listing-marker-filter-unavailable",
                "listing marker filter is unavailable",
                StatusCode::SERVICE_UNAVAILABLE,
                None,
            )
        })?;

    Ok(Json(ListingMarkerFilterResponse {
        filter_hash: registered.filter_hash,
    }))
}
