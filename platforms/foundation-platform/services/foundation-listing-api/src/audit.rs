//! The listing service's audit events: who wrote or looked at what, in the same transaction as what they did.

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use foundation_shared_kernel::staff_address;
use serde_json::{json, Value};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::AppState;

/// Who makes a write, as its audit event names it.
#[derive(Clone, Copy)]
pub enum Actor<'a> {
    /// A member, by the token's subject: source `listing`, the actor verified.
    Member(&'a str),
    /// A staff member who writes, by the token's subject: as a member, and the event says where they worked from.
    Staff(&'a str),
    /// A staff member who only read.
    Looking(&'a str),
    /// The erasure run: source `erasure`, its own, so it never writes an event that reads as the listing service's.
    Erasure,
    /// The daily standing run (`hold`): source `standing`, its own, a system's change, no person's.
    Standing,
    /// The service itself (`placing::reask`): source `listing`, a system's change, no person's.
    System,
}

/// One audit event of `actor`'s source in `tx` for the listing `listing_id`, its action `listing.<action>`.
#[allow(clippy::too_many_arguments)]
pub async fn audit(
    tx: &mut PgConnection,
    action: &str,
    actor: Actor<'_>,
    listing_id: Uuid,
    before: Option<&Value>,
    after: &Value,
    reason: Option<&str>,
) -> Result<(), sqlx::Error> {
    audit_object(
        tx,
        "listing",
        &format!("listing.{action}"),
        actor,
        &listing_id.to_string(),
        before,
        after,
        reason,
    )
    .await
}

/// One audit event of `actor`'s source in `tx`: `action` on the object `object_type` `object_id`.
#[allow(clippy::too_many_arguments)]
pub async fn audit_object(
    tx: &mut PgConnection,
    object_type: &str,
    action: &str,
    actor: Actor<'_>,
    object_id: &str,
    before: Option<&Value>,
    after: &Value,
    reason: Option<&str>,
) -> Result<(), sqlx::Error> {
    let event_id = Uuid::now_v7();
    let operation = match (actor, before) {
        (Actor::Looking(_), _) => "access",
        (_, None) => "create",
        (_, Some(_)) => "modify",
    };
    let staff = matches!(actor, Actor::Staff(_) | Actor::Looking(_));
    let noted = staff.then(|| staff_address::noted(after));
    let after = noted.as_ref().unwrap_or(after);
    let (source, kind, subject, verified) = match actor {
        Actor::Member(subject) | Actor::Staff(subject) | Actor::Looking(subject) => {
            ("listing", "unlinked", subject, true)
        }
        Actor::Erasure => ("erasure", "system", "erase-owner", false),
        Actor::Standing => ("standing", "system", "hold", false),
        Actor::System => ("listing", "system", "place", false),
    };
    sqlx::query(
        "SELECT listing.audit($1, now(), $10, $2, $3, $4, $11, NULL, $5, NULL, \
         $12, NULL, $13, $6, $7, $8, $9, NULL, NULL, 'succeeded', NULL, NULL)",
    )
    .bind(event_id)
    .bind(event_id.to_string())
    .bind(action)
    .bind(operation)
    .bind(subject)
    .bind(object_id)
    .bind(before)
    .bind(after)
    .bind(reason)
    .bind(source)
    .bind(kind)
    .bind(verified)
    .bind(object_type)
    .execute(&mut *tx)
    .await
    .map(|_| ())
}

/// `answer`, once the `staff` member's look at the `ids` it shows is on record: a look that cannot be recorded is not
/// answered. One event names them all; none is written for an empty page.
pub async fn looked(
    state: &AppState,
    staff: &str,
    action: &str,
    ids: &[Uuid],
    answer: Json<Value>,
) -> Response {
    let object_id = match ids {
        [] => return answer.into_response(),
        [id] => id.to_string(),
        _ => "review".to_owned(),
    };
    let object_type = action.split('.').next().unwrap_or(action);
    let written = async {
        let mut connection = state.pool.acquire().await?;
        let after = json!({ "seen": ids });
        let actor = Actor::Looking(staff);
        audit_object(
            &mut connection,
            object_type,
            action,
            actor,
            &object_id,
            None,
            &after,
            None,
        )
        .await
    };
    match written.await {
        Ok(()) => answer.into_response(),
        Err(error) => {
            tracing::error!(%error, "a staff member's look was not recorded");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}
