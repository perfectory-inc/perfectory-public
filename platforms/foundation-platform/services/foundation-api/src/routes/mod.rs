//! The service's routes, each behind its door, and the documents they publish.

use axum::{http::StatusCode, Router};
use service_shell::{Api, Identities, Limits, Problem, Violation};

use crate::state::AppState;

mod catalog;
mod data_catalog;
mod door;
mod lineage_review;
mod staff_accounts;

pub use catalog::catalog_openapi_document;
pub use data_catalog::data_catalog_openapi_document;
pub use lineage_review::lineage_review_openapi_document;
pub use staff_accounts::staff_accounts_openapi_document;

/// What a handler answers, or the refusal.
type Answer<T> = Result<T, Problem>;

/// A value of the question that does not read, by its name and never by what was sent.
fn bad_query(field: &str, says: &str) -> Problem {
    Problem::new(
        StatusCode::BAD_REQUEST,
        "bad_query",
        "주소의 물음을 읽지 못했습니다.",
    )
    .at(vec![Violation {
        field: field.to_owned(),
        detail: says.to_owned(),
    }])
}

/// Every route of the service.
fn api() -> Api<AppState> {
    catalog::api()
        .beside(lineage_review::api())
        .beside(data_catalog::api())
        .beside(staff_accounts::api())
}

/// The service, its callers known by `identities`.
///
/// # Errors
/// A door asks what `identities` do not hold.
pub fn router(state: &AppState, identities: Identities) -> anyhow::Result<Router> {
    api().router(state, identities, Limits::default())
}

#[cfg(test)]
mod tests;
