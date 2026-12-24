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
    members::{Kind, Membership, Standing},
    write::{Refusal, Writes},
    AppState,
};

/// The refusal of posting by a lister a reviewer's decision restricts: the `member`, the office or the business.
pub async fn posting_refused(
    state: &AppState,
    member: Option<Uuid>,
    brokerage: Option<Uuid>,
    business: Option<Uuid>,
) -> Option<Refusal> {
    match crate::report::restricted(&state.pool, member, brokerage, business).await {
        Ok(until) => until.map(refused_until),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "a restriction read failed");
            Some(StatusCode::SERVICE_UNAVAILABLE.into_response())
        }
    }
}

/// The refusal of posting by a lister of `kind` whose `membership` ended, or whose office or business is not open: it
/// keeps its listings and lists nothing new until it opens again.
pub fn standing_refused(kind: Kind, membership: Option<&Membership>) -> Option<Refusal> {
    let (reason, detail) = match (kind, membership.map(|held| held.standing)) {
        (_, Some(Standing::Open)) => return None,
        (_, None) => (
            "lister_left",
            "the lister is no longer of the office or business",
        ),
        (Kind::Brokerage, Some(Standing::Paused)) => {
            ("office_suspended", "the office is suspended")
        }
        (Kind::Brokerage, Some(Standing::Closed)) => ("office_closed", "the office is closed"),
        (Kind::Business, Some(Standing::Paused)) => (
            "business_suspended",
            "the tax office holds the business suspended",
        ),
        (Kind::Business, Some(Standing::Closed)) => (
            "business_closed",
            "the tax office holds the business closed",
        ),
    };
    Some(refused_for(reason, &json!({ "detail": detail })))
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
