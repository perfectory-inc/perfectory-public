//! What a service writes in the platform's one audit log, `audit.event`: who did what to which, in the transaction of
//! what they did.
//!
//! A service's database role may add a row there and nothing else: it reads, changes and removes none. A row stays after
//! whoever it is about is erased, so it holds ids, codes and the names of columns, never a name, a contact, what a paper
//! says or what a person wrote.

use std::collections::BTreeSet;

use async_trait::async_trait;
use foundation_shared_kernel::{staff_address, MemberId};
use serde_json::{json, Map, Value};
use sqlx::{PgConnection, PgPool};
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

/// What a staff member was answered: the route and the ids in it, never what it showed.
#[derive(Clone, Debug)]
pub struct Look {
    /// The staff member, by the number they sign in as.
    pub staff: String,
    /// The method and the route's template.
    pub route: String,
    /// The ids the address named, by the names the template gives them.
    pub path: Vec<(String, String)>,
    /// The ids of the rows the answer listed, by the same names.
    pub seen: Map<String, Value>,
    /// The members whose values were opened for it, and the one the address named.
    pub members: BTreeSet<MemberId>,
}

impl Look {
    /// Whether it was a list, and no one thing they opened.
    #[must_use]
    pub fn listed(&self) -> bool {
        self.path.is_empty() && self.route.starts_with("GET ")
    }

    /// What it was of: the first thing the address names, or the route.
    fn of(&self) -> (&str, &str) {
        self.path.first().map_or_else(
            || {
                (
                    "route",
                    self.route.split_once(' ').map_or("", |(_, path)| path),
                )
            },
            |(name, id)| (name.strip_suffix("_id").unwrap_or(name), id.as_str()),
        )
    }
}

/// Keeps what staff were answered. The door of staff asks it before the answer leaves.
#[async_trait]
pub trait Looks: Send + Sync {
    /// Keeps `look`.
    ///
    /// # Errors
    /// It was not kept, and what they asked for is not to be answered.
    async fn keep(&self, look: &Look) -> anyhow::Result<()>;
}

/// Keeps them in the log, as events of one service.
#[derive(Clone, Debug)]
pub struct InTheLog {
    /// The service's store.
    pub pool: PgPool,
    /// Which writer the service is.
    pub source: &'static str,
    /// The action of a look at one thing.
    pub read: &'static str,
    /// The action of a look at a list.
    pub list: &'static str,
}

#[async_trait]
impl Looks for InTheLog {
    async fn keep(&self, look: &Look) -> anyhow::Result<()> {
        let path: Map<String, Value> = look
            .path
            .iter()
            .map(|(name, id)| (name.clone(), json!(id)))
            .collect();
        let after = json!({
            "route": look.route,
            "path": path,
            "seen": look.seen,
            "member_ids": look.members,
        });
        let event = Event {
            source: self.source,
            action: if look.listed() { self.list } else { self.read },
            operation: "access",
            by: By::Staff(&look.staff),
            to: look.of(),
            before: None,
            after: Some(&after),
        };
        Ok(record(&mut *self.pool.acquire().await?, &event).await?)
    }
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
    let nothing = json!({});
    let noted = matches!(event.by, By::Staff(_))
        .then(|| staff_address::noted(event.after.unwrap_or(&nothing)));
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
