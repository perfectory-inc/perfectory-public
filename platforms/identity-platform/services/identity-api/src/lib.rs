//! Identity Platform HTTP deployable composition.

pub mod environment;
mod error;
mod openapi;
mod routes;
/// Staff accounts and their rights.
pub mod staff_accounts;
/// Production and test composition state.
pub mod state;

use std::sync::Arc;

use axum::Router;

pub use openapi::openapi_document;
pub use state::{AppState, ProductionConfig, StaffAdministration};

/// Builds the Identity HTTP router from an explicit application state.
pub fn router(state: Arc<AppState>) -> Router {
    routes::router(state)
}
