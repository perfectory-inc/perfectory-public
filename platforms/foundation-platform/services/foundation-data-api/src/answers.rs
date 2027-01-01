//! `GET /v1/answers/{dataset}/{name}`: an answer a lane finished, as it lies on S3.
//!
//! A question whose one answer is the same for everybody tells where that answer lies. The name is the answer's own
//! fingerprint, so what was given once is kept for good, by the reader and by the caches on the way.

use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use foundation_serving_files::shape::Name;

use crate::{
    refusal::Refusal,
    serving::{Reading, Serving, DEAL_REGIONS, FACTORY_POINTS},
};

/// The datasets of such answers. The files of the others are the service's own to read.
const FINISHED: [&str; 2] = [FACTORY_POINTS, DEAL_REGIONS];

/// Where the finished answer `key` of a dataset lies in the edition asked for.
///
/// # Errors
/// It has no such answer (503).
pub fn lies_at(reading: &Reading, dataset: &str, key: &str) -> Result<Redirect, Refusal> {
    let name = reading
        .file(dataset, key)
        .map_err(|error| Refusal::unread(&error))?;
    Ok(Redirect::temporary(&format!(
        "/v1/answers/{dataset}/{name}"
    )))
}

/// A finished answer, by the name a question told. It never changes.
///
/// # Errors
/// No answer has such a name (404), or it cannot be read now (503).
#[utoipa::path(
    get,
    path = "/v1/answers/{dataset}/{name}",
    security(()),
    params(
        ("dataset" = String, Path, description = "What it answers"),
        ("name" = String, Path, description = "Its fingerprint and the run that wrote it")
    ),
    responses(
        (status = 200, description = "The answer to the question that told its name, gzipped whatever is asked for", body = serde_json::Value),
        (status = 404, description = "No answer has this name"),
        (status = 503, description = "It cannot be read now")
    )
)]
pub async fn answer(
    State(serving): State<Serving>,
    Path((dataset, name)): Path<(String, String)>,
) -> Result<Response, Refusal> {
    let nowhere = || Refusal(StatusCode::NOT_FOUND, "no such answer".to_owned());
    let name: Name = name.parse().map_err(|_| nowhere())?;
    if !FINISHED.contains(&dataset.as_str()) {
        return Err(nowhere());
    }
    let body = serving
        .file(&dataset, &name)
        .await
        .map_err(|error| Refusal::unread(&error))?
        .ok_or_else(nowhere)?;
    let headers = [
        (header::CONTENT_TYPE, "application/json".to_owned()),
        (header::CONTENT_ENCODING, "gzip".to_owned()),
        (
            header::CACHE_CONTROL,
            "public, max-age=31536000, immutable".to_owned(),
        ),
        (header::ETAG, format!("\"{name}\"")),
    ];
    Ok((headers, body).into_response())
}
