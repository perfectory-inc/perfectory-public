//! What every answer keeps to, whichever route it is of.

use std::time::Duration;

use axum::{
    http::{header, HeaderValue, StatusCode},
    middleware::map_response,
    response::Response,
    Router,
};
use tower_http::{catch_panic::CatchPanicLayer, timeout::TimeoutLayer};

/// The longest a request takes, its wait for a turn included; what it reads then is let go.
const REQUEST_LIMIT: Duration = Duration::from_secs(3);

/// `routes`, a panic in one of which is that request's 500, which take no longer than [`REQUEST_LIMIT`] and whose 503
/// says when to ask again.
pub fn within_limits(routes: Router) -> Router {
    routes
        .layer(CatchPanicLayer::new())
        .layer(TimeoutLayer::with_status_code(
            StatusCode::SERVICE_UNAVAILABLE,
            REQUEST_LIMIT,
        ))
        .layer(map_response(|mut response: Response| async move {
            if response.status() == StatusCode::SERVICE_UNAVAILABLE {
                let after = HeaderValue::from_static("2");
                response.headers_mut().insert(header::RETRY_AFTER, after);
            }
            response
        }))
}
