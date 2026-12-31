//! The listing service's audit events: who wrote or looked at what, in the same transaction as what they did.

use foundation_shared_kernel::staff_address;
use serde_json::{json, Value};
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
        Actor::Standing => ("standing", "system", "wind_up", false),
        Actor::System => ("listing", "system", "place", false),
    };
    sqlx::query(
        "SELECT listing.audit($1, now(), $9, $2, $3, $4, $10, NULL, $5, NULL, \
         $11, NULL, $12, $6, $7, $8, NULL, NULL, NULL, 'succeeded', NULL, NULL)",
    )
    .bind(event_id)
    .bind(event_id.to_string())
    .bind(action)
    .bind(operation)
    .bind(subject)
    .bind(object_id)
    .bind(before)
    .bind(after)
    .bind(source)
    .bind(kind)
    .bind(verified)
    .bind(object_type)
    .execute(&mut *tx)
    .await
    .map(|_| ())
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
