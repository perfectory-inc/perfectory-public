//! The listing service's audit events: who wrote what, in the same transaction as what they did.

use serde_json::Value;
use service_shell::audit::{record, By, Event, InTheLog};
use sqlx::{PgConnection, PgPool};

/// Who makes a write, as its audit event names it.
#[derive(Clone, Copy, Debug)]
pub enum Actor<'a> {
    /// A member, by the token's subject: source `listing`, the actor verified.
    Member(&'a str),
    /// A staff member who writes, by the token's subject: as a member, and the event says where they worked from.
    Staff(&'a str),
    /// The erasure run: source `erasure`, its own, so it never writes an event that reads as the listing service's.
    Erasure,
    /// The daily standing run (`wind_up`): source `standing`, its own, a system's change, no person's.
    Standing,
    /// The service itself (a place it was told late): source `listing`, a system's change, no person's.
    System,
}

/// Where staff's looks are kept: the log, in `pool`.
#[must_use]
pub const fn looks(pool: PgPool) -> InTheLog {
    InTheLog {
        pool,
        source: "listing",
        read: "listing.staff_read",
        list: "listing.staff_list",
    }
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
    let operation = if before.is_none() { "create" } else { "modify" };
    let (source, by) = match actor {
        Actor::Member(subject) => ("listing", By::Caller(subject)),
        Actor::Staff(subject) => ("listing", By::Staff(subject)),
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
