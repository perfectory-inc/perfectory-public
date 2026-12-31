//! What a service writes in the platform's one audit log, `audit.event`: who did what to which, in the transaction of
//! what they did.
//!
//! A service's database role may add a row there and nothing else: it reads, changes and removes none. A row stays after
//! whoever it is about is erased, so it holds ids, codes and the names of columns, never a name, a contact, what a paper
//! says or what a person wrote.

use foundation_shared_kernel::staff_address;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::request;

/// Who did it.
#[derive(Clone, Copy, Debug)]
pub enum By<'a> {
    /// Whom the door let in, by their number.
    Caller(&'a str),
    /// A staff member whom the door let in, by the number they sign in as: the event says where they work from too.
    Staff(&'a str),
    /// One of our own programs, by its name.
    Program(&'a str),
    /// The person who started a program with an order, as GitHub knows them (`github:<id>`): the event is their order,
    /// not yet what came of it.
    Order(&'a str),
}

/// One event.
#[derive(Clone, Copy, Debug)]
pub struct Event<'a> {
    /// Which writer it is of (`config/audit-events.contract.json`): the database lets each role write its own alone.
    pub source: &'a str,
    /// What was done.
    pub action: &'a str,
    /// The kind of thing that is: `create`, `modify`, `remove`, `execute` or `access`.
    pub operation: &'a str,
    /// Who did it.
    pub by: By<'a>,
    /// What it was done to: its kind and its id.
    pub to: (&'a str, &'a str),
    /// How that stood.
    pub before: Option<&'a Value>,
    /// How that stands, or what was seen of it.
    pub after: Option<&'a Value>,
}

/// Writes `event` in `tx`, with the number of the request being answered.
///
/// # Errors
/// The store refuses the write, and what `tx` did must not stand without it.
pub async fn record(tx: &mut PgConnection, event: &Event<'_>) -> sqlx::Result<()> {
    let id = Uuid::now_v7();
    let (kind, subject, external, verified) = match event.by {
        By::Caller(who) => ("unlinked", Some(who), None, true),
        By::Staff(who) => ("staff", Some(who), None, true),
        By::Program(name) => ("system", Some(name), None, false),
        By::Order(who) => ("unlinked", None, Some(who), false),
    };
    let noted = match (event.by, event.after) {
        (By::Staff(_), Some(after)) => Some(staff_address::noted(after)),
        _ => None,
    };
    let result = match event.by {
        By::Order(_) => "requested",
        _ => "succeeded",
    };
    sqlx::query(
        "SELECT audit.append($1, now(), $2, $1::text, $3, $4, $5, NULL, $6, $7, $8, NULL, $9, $10, $11, $12, NULL, \
         NULL, NULL, $13, NULL, NULL, $14)",
    )
    .bind(id)
    .bind(event.source)
    .bind(event.action)
    .bind(event.operation)
    .bind(kind)
    .bind(subject)
    .bind(external)
    .bind(verified)
    .bind(event.to.0)
    .bind(event.to.1)
    .bind(event.before)
    .bind(noted.as_ref().or(event.after))
    .bind(result)
    .bind(request::answering())
    .execute(tx)
    .await
    .map(drop)
}
