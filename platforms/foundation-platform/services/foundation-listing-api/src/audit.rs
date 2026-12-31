//! The listing service's audit events: who wrote or looked at what, in the same transaction as what they did.

use serde_json::{json, Value};
use service_shell::audit::{record, By, Event};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

/// Who makes a write, as its audit event names it.
#[derive(Clone, Copy, Debug)]
pub enum Actor<'a> {
    /// A member, by the token's subject: source `listing`, the actor verified.
    Member(&'a str),
    /// A staff member who writes, by the token's subject: as a member, and the event says where they worked from.
    Staff(&'a str),
    /// A staff member who only read.
    Looking(&'a str),
    /// The erasure run: source `erasure`, its own, so it never writes an event that reads as the listing service's.
    Erasure,
    /// The daily standing run (`wind_up`): source `standing`, its own, a system's change, no person's.
    Standing,
    /// The service itself (a place it was told late): source `listing`, a system's change, no person's.
    System,
}

/// One audit event of `actor`'s source in `tx`: `action` on the object `object_type` `object_id`.
///
/// Its row can never be changed or removed, so `before` and `after` hold ids and codes; what a person wrote is on the row
/// it was written of.
///
/// # Errors
/// The store refuses the write.
pub async fn audit_object(
    tx: &mut PgConnection,
    object_type: &str,
    action: &str,
    actor: Actor<'_>,
    object_id: &str,
    before: Option<&Value>,
    after: &Value,
) -> Result<(), sqlx::Error> {
    let operation = match (actor, before) {
        (Actor::Looking(_), _) => "access",
        (_, None) => "create",
        (_, Some(_)) => "modify",
    };
    let (source, by) = match actor {
        Actor::Member(subject) => ("listing", By::Caller(subject)),
        Actor::Staff(subject) | Actor::Looking(subject) => ("listing", By::Staff(subject)),
        Actor::Erasure => ("erasure", By::Program("erase-owner")),
        Actor::Standing => ("standing", By::Program("wind_up")),
        Actor::System => ("listing", By::Program("place")),
    };
    let event = Event {
        source,
        action,
        operation,
        by,
        to: (object_type, object_id),
        before,
        after: Some(after),
    };
    record(tx, &event).await
}

/// Records that the `staff` member looked at the `ids` an answer shows, before it is given: a look that cannot be recorded
/// is not answered. One event names them all; none is written for an empty page.
///
/// # Errors
/// The store refuses the write.
pub async fn looked(
    pool: &PgPool,
    staff: &str,
    action: &str,
    ids: &[Uuid],
) -> Result<(), sqlx::Error> {
    let object_id = match ids {
        [] => return Ok(()),
        [id] => id.to_string(),
        _ => "review".to_owned(),
    };
    let mut connection = pool.acquire().await?;
    audit_object(
        &mut connection,
        action.split('.').next().unwrap_or(action),
        action,
        Actor::Looking(staff),
        &object_id,
        None,
        &json!({ "seen": ids }),
    )
    .await
}
