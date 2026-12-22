//! What a reviewer reads: the listings waiting for review, and one listing with where its parcel is.

// A refusal is the request's answer itself, made once per request: boxing it buys nothing.
#![allow(clippy::result_large_err)]

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    held, in_review,
    listed::location,
    write::{status, verified, writes, Refusal},
    AppState,
};

/// Who reads for review: a token holding one of the contract's `reviewers` roles, or one of its `probe_reviewers`, who
/// reads and decides the member flow probe's listings alone.
pub(crate) struct Reviewer {
    pub(crate) subject: String,
    /// Only a probe's: this reviewer holds no `reviewers` role.
    pub(crate) probes_alone: bool,
}

impl Reviewer {
    /// The refusal of a listing this reviewer may not have.
    pub(crate) fn refused(&self, probe: bool) -> Option<Refusal> {
        (self.probes_alone && !probe).then(not_a_probes)
    }
}

/// A probe's reviewer asked for a listing no probe made.
pub(crate) fn not_a_probes() -> Refusal {
    status(StatusCode::FORBIDDEN, "the listing is no probe's")
}

/// The [`Reviewer`] the caller of `headers` is, or the refusal. It asks the member service nothing.
pub(crate) async fn reviewer(state: &AppState, headers: &HeaderMap) -> Result<Reviewer, Refusal> {
    let writes = writes(state)?;
    let (_, verified) = verified(writes, headers).await?;
    let (staff, probes) = writes.lifecycle.reviews(&verified.roles);
    if !staff && !probes {
        return Err(status(
            StatusCode::FORBIDDEN,
            "only a reviewer reads listings for review",
        ));
    }
    Ok(Reviewer {
        subject: verified.subject,
        probes_alone: !staff,
    })
}

/// The page a review list asks for.
#[derive(Debug, Deserialize)]
pub struct ReviewPage {
    pub(crate) limit: Option<i64>,
    pub(crate) cursor: Option<String>,
}

/// The most listings one review page holds, and how many it holds unasked.
pub(crate) const REVIEW_LIMIT: (i64, i64) = (200, 50);

/// The key a review page starts after, `<microseconds>.<listing id>`, as the page before gave it.
pub(crate) fn review_cursor(cursor: &str) -> Option<(i64, Uuid)> {
    let (waited, id) = cursor.split_once('.')?;
    Some((waited.parse().ok()?, id.parse().ok()?))
}

/// `GET /v1/review/listings`: the listings waiting for review, the longest waiting first; staff see no probe's. A listing's version is in its
/// document; a publish or a reject names it in `If-Match`.
pub async fn review_queue(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(page): Query<ReviewPage>,
) -> Response {
    let reviewer = match reviewer(&state, &headers).await {
        Ok(reviewer) => reviewer,
        Err(refusal) => return refusal,
    };
    let limit = page.limit.unwrap_or(REVIEW_LIMIT.1);
    if !(1..=REVIEW_LIMIT.0).contains(&limit) {
        return status(StatusCode::BAD_REQUEST, "limit is 1 to 200");
    }
    let after = match page.cursor.as_deref().map(review_cursor) {
        None => None,
        Some(Some(after)) => Some(after),
        Some(None) => return status(StatusCode::BAD_REQUEST, "cursor is one a page gave"),
    };
    match in_review(&state.pool, after, limit + 1, reviewer.probes_alone).await {
        Ok(mut rows) => {
            let more = rows.len() > usize::try_from(limit).unwrap_or(usize::MAX);
            rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            let next_cursor = more
                .then(|| rows.last().map(|(_, waited, id)| format!("{waited}.{id}")))
                .flatten();
            let listings: Vec<Value> = rows.into_iter().map(|(document, _, _)| document).collect();
            Json(json!({ "listings": listings, "next_cursor": next_cursor })).into_response()
        }
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "the review list read failed");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// `GET /v1/review/listings/{listing_id}`: a listing's newest version, whatever its status, and where its parcel is: a
/// lot number written wrong is caught here, before anyone sees the listing.
pub async fn review_one(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(listing_id): Path<Uuid>,
) -> Response {
    let reviewer = match reviewer(&state, &headers).await {
        Ok(reviewer) => reviewer,
        Err(refusal) => return refusal,
    };
    let read = async {
        let Some(held) = held(&state.pool, listing_id).await? else {
            return Ok(None);
        };
        let location = match held.document["primary_pnu"].as_str() {
            Some(pnu) => location(&state.pool, pnu).await?,
            None => None,
        };
        anyhow::Ok(Some((held, location)))
    };
    match read.await {
        Ok(Some((held, location))) => reviewer.refused(held.probe).unwrap_or_else(|| {
            Json(json!({
                "listing": held.document, "business_id": held.business, "location": location
            }))
            .into_response()
        }),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%listing_id, error = format!("{error:#}"), "a listing read failed");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}
