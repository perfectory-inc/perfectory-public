//! A refusal, as JSON.

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};

/// A request that is not answered, and why.
#[derive(Debug)]
pub struct Refusal(pub StatusCode, pub String);

impl Refusal {
    /// Nothing is answered before the first edition was read.
    #[must_use]
    pub fn opening() -> Self {
        Self(
            StatusCode::SERVICE_UNAVAILABLE,
            "no edition was read yet".to_owned(),
        )
    }

    /// What the answer is made of could not be read, which a later asking may find again.
    #[must_use]
    pub fn unread(error: &anyhow::Error) -> Self {
        tracing::warn!(error = format!("{error:#}"), "an answer could not be read");
        Self(
            StatusCode::SERVICE_UNAVAILABLE,
            "it cannot be read now".to_owned(),
        )
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}
