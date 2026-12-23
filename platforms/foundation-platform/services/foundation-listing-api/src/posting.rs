//! Whether a listing's lister may post now: the standing of its owner, office and business, which a new listing, a submit
//! and a reviewer's publish all ask. A refusal says it with a `reason` of its own, as the caller may be another.

use axum::{
    http::StatusCode,
    response::{IntoResponse, Json},
};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    write::{Refusal, Writes},
    AppState,
};

/// The refusal of posting by the lister: a business the tax office does not hold open, or a `member`, an office or a
/// business a reviewer's decision restricts.
pub async fn posting_refused(
    state: &AppState,
    writes: &Writes,
    member: Option<Uuid>,
    brokerage: Option<Uuid>,
    business: Option<Uuid>,
) -> Option<Refusal> {
    if let Some(refusal) = tax_office_refuses(writes, business).await {
        return Some(refusal);
    }
    match crate::report::restricted(&state.pool, member, brokerage, business).await {
        Ok(until) => until.map(refused_until),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "a restriction read failed");
            Some(StatusCode::SERVICE_UNAVAILABLE.into_response())
        }
    }
}

/// The refusal of bringing back a listing a report's decision took down: it only closes from then on.
pub async fn taken_down_refused(
    state: &AppState,
    writes: &Writes,
    listing_id: Uuid,
) -> Option<Refusal> {
    match crate::report::taken_down(&state.pool, &writes.lifecycle.report, listing_id).await {
        Ok(taken_down) => taken_down.then(|| {
            refused_for(
                "taken_down",
                &json!({ "detail": "a report's decision took the listing down" }),
            )
        }),
        Err(error) => {
            tracing::error!(%listing_id, error = format!("{error:#}"), "a report decision read failed");
            Some(StatusCode::SERVICE_UNAVAILABLE.into_response())
        }
    }
}

/// The refusal of a business's listing when the tax office, asked now, holds the business suspended or closed: a new
/// listing or one submitted for review waits until it opens (the daily standing run's rule, asked again as it lists).
async fn tax_office_refuses(writes: &Writes, business: Option<Uuid>) -> Option<Refusal> {
    let standing = writes.members.standing(business?).await?;
    matches!(standing.as_str(), "suspended" | "closed").then(|| {
        refused_for(
            &format!("business_{standing}"),
            &json!({ "detail": format!("the tax office holds the business {standing}") }),
        )
    })
}

/// The answer to a write by a restricted member or office.
fn refused_until(until: DateTime<Utc>) -> Refusal {
    let until = until.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    refused_for(
        "posting_restricted",
        &json!({ "detail": format!("posting is restricted until {until}"), "until": until }),
    )
}

/// A `403` whose `reason` tells the lister's standing from the caller's own lack of a right, for the screen's words.
pub fn refused_for(reason: &str, said: &Value) -> Refusal {
    let mut said = said.clone();
    said["reason"] = json!(reason);
    (StatusCode::FORBIDDEN, Json(said)).into_response()
}
