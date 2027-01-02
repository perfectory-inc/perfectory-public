//! The record of every right given and taken (`identity.audit_event`), and the data roles this platform keeps itself.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use tokio::sync::{Mutex, OwnedMutexGuard};
use utoipa::ToSchema;
use uuid::Uuid;

use super::account::Rights;

/// One change of staff accounts at a time, over every copy of this program.
const ONE_AT_A_TIME: i64 = 0x5354_4146_4652_4754;

/// Who does something: a staff member, by their row and their Zitadel number.
#[derive(Debug, Clone)]
pub struct Actor {
    pub staff_id: Uuid,
    pub subject: String,
}

/// What is done to one account, from its asking to its end: two rows of one `change_id`.
#[derive(Debug, Clone)]
pub struct Entry {
    pub change_id: Uuid,
    /// None is this program's own daily look.
    pub actor: Option<Actor>,
    pub action: &'static str,
    pub operation: &'static str,
    pub account: String,
    pub before: Option<Value>,
    pub after: Option<Value>,
    pub reason: String,
}

/// How far a change is.
#[derive(Debug, Clone, Copy)]
pub enum Outcome<'a> {
    Requested,
    Succeeded,
    Failed(&'a str),
}

/// The newest row of an account: what it says the account holds, and what it held before while nobody knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    Known(Rights),
    /// A change that failed, or whose end was never written: it may have been done in part.
    Unsettled {
        before: Rights,
        asked: Rights,
    },
    /// The account left the staff organization, and that was told once.
    Gone,
}

/// One row of the record, in the words of the platform's audit events. A person is a number here.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct StaffAuditEvent {
    event_id: Uuid,
    occurred_at: DateTime<Utc>,
    action: String,
    operation: String,
    /// `staff` or `system`.
    actor_kind: String,
    actor_staff_id: Option<Uuid>,
    actor_subject: Option<String>,
    object_type: String,
    object_id: String,
    #[schema(value_type = Option<Object>)]
    before: Option<Value>,
    #[schema(value_type = Option<Object>)]
    after: Option<Value>,
    reason: Option<String>,
    /// `requested`, `succeeded` or `failed`.
    result: String,
    error: Option<String>,
    change_id: Uuid,
}

/// The record's table and the staff's own rows.
pub struct Ledger {
    pool: PgPool,
    turn: Arc<Mutex<()>>,
}

/// Every other change is held off until this is dropped.
pub struct Alone {
    _held: Transaction<'static, Postgres>,
    _turn: OwnedMutexGuard<()>,
}

type Newest = (String, Option<Value>, Option<Value>, String, String);

impl Ledger {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            turn: Arc::default(),
        }
    }

    /// Holds every other change off until the answer is dropped.
    pub async fn alone(&self) -> sqlx::Result<Alone> {
        // Those of this program wait here, without a connection: waiting with one, they would leave none to who is let in.
        let turn = Arc::clone(&self.turn).lock_owned().await;
        let mut held = self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(ONE_AT_A_TIME)
            .execute(&mut *held)
            .await?;
        Ok(Alone {
            _held: held,
            _turn: turn,
        })
    }

    pub async fn append(&self, entry: &Entry, outcome: Outcome<'_>) -> sqlx::Result<()> {
        let (result, error) = match outcome {
            Outcome::Requested => ("requested", None),
            Outcome::Succeeded => ("succeeded", None),
            Outcome::Failed(error) => {
                ("failed", Some(error.chars().take(1000).collect::<String>()))
            }
        };
        sqlx::query(
            "INSERT INTO identity.audit_event
                 (event_id, action, operation, actor_kind, actor_staff_id, actor_subject, object_type, object_id,
                  before, after, reason, result, error, change_id)
             VALUES ($1, $2, $3, $4, $5, $6, 'staff_account', $7, $8, $9, $10, $11, $12, $13)",
        )
        .bind(Uuid::now_v7())
        .bind(entry.action)
        .bind(entry.operation)
        .bind(if entry.actor.is_some() { "staff" } else { "system" })
        .bind(entry.actor.as_ref().map(|actor| actor.staff_id))
        .bind(entry.actor.as_ref().map(|actor| &actor.subject))
        .bind(&entry.account)
        .bind(&entry.before)
        .bind(&entry.after)
        .bind(&entry.reason)
        .bind(result)
        .bind(error)
        .bind(entry.change_id)
        .execute(&self.pool)
        .await
        .map(drop)
    }

    /// What each account's newest row about its rights says.
    pub async fn recorded(&self) -> anyhow::Result<BTreeMap<String, Recorded>> {
        let rows: Vec<Newest> = sqlx::query_as(
            "SELECT DISTINCT ON (object_id) object_id, before, after, result, action
             FROM identity.audit_event
             WHERE object_type = 'staff_account' AND after IS NOT NULL
             ORDER BY object_id, occurred_at DESC, event_id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|(account, before, after, result, action)| {
                Ok((account, said(before, after, &result, &action)?))
            })
            .collect()
    }

    /// When a password link was asked for, by account, since `since`.
    pub async fn links(&self, since: DateTime<Utc>) -> sqlx::Result<Vec<(String, DateTime<Utc>)>> {
        sqlx::query_as(
            "SELECT object_id, occurred_at FROM identity.audit_event
             WHERE action = 'staff.password_link' AND result = 'requested' AND occurred_at >= $1",
        )
        .bind(since)
        .fetch_all(&self.pool)
        .await
    }

    /// The rows of `since` and after it, the oldest first, at most `limit`.
    pub async fn since(
        &self,
        since: DateTime<Utc>,
        limit: i64,
    ) -> sqlx::Result<Vec<StaffAuditEvent>> {
        sqlx::query_as(
            "SELECT event_id, occurred_at, action, operation, actor_kind, actor_staff_id, actor_subject, object_type,
                    object_id, before, after, reason, result, error, change_id
             FROM identity.audit_event
             WHERE occurred_at >= $1
             ORDER BY occurred_at, event_id LIMIT $2",
        )
        .bind(since)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
    }

    /// When the record was last held against Zitadel.
    pub async fn last_look(&self) -> sqlx::Result<Option<DateTime<Utc>>> {
        sqlx::query_scalar(
            "SELECT max(occurred_at) FROM identity.audit_event WHERE action = 'staff.compared'",
        )
        .fetch_one(&self.pool)
        .await
    }

    /// Writes that the record was held against Zitadel: how many accounts, and how many of them differed.
    pub async fn looked(&self, accounts: usize, differed: usize) -> sqlx::Result<()> {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO identity.audit_event
                 (event_id, action, operation, actor_kind, object_type, object_id, after, reason, result, change_id)
             VALUES ($1, 'staff.compared', 'access', 'system', 'staff_accounts', 'all', $2,
                     '하루 한 번 권한과 기록을 견준다', 'succeeded', $1)",
        )
        .bind(id)
        .bind(json!({"accounts": accounts, "differed": differed}))
        .execute(&self.pool)
        .await
        .map(drop)
    }

    /// The Zitadel numbers of who holds the data roles' administrator.
    pub async fn masters(&self) -> sqlx::Result<BTreeSet<String>> {
        let held: Vec<String> = sqlx::query_scalar(
            "SELECT staff.zitadel_subject FROM identity.staff_role
             JOIN identity.staff ON staff.id = staff_role.staff_id
             WHERE staff_role.role_code = 'MASTER_ADMIN'",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(held.into_iter().collect())
    }

    /// The data roles the person holds.
    pub async fn data_roles(&self, subject: &str) -> sqlx::Result<Vec<String>> {
        sqlx::query_scalar(
            "SELECT role_code FROM identity.staff_role
             JOIN identity.staff ON staff.id = staff_role.staff_id
             WHERE staff.zitadel_subject = $1 ORDER BY role_code",
        )
        .bind(subject)
        .fetch_all(&self.pool)
        .await
    }

    /// Takes every data role the person holds.
    pub async fn take_data_roles(&self, subject: &str) -> sqlx::Result<()> {
        sqlx::query(
            "DELETE FROM identity.staff_role
             WHERE staff_id = (SELECT id FROM identity.staff WHERE zitadel_subject = $1)",
        )
        .bind(subject)
        .execute(&self.pool)
        .await
        .map(drop)
    }

    /// The person's own row, without a data role: a session is a row's.
    pub async fn enroll(&self, subject: &str, email: &str) -> sqlx::Result<()> {
        // Their number for a name: the one name there is stands in Zitadel, and a copy here would differ after a change.
        sqlx::query(
            "INSERT INTO identity.staff (id, zitadel_subject, email, display_name) VALUES ($1, $2, $3, $2)
             ON CONFLICT (zitadel_subject) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(subject)
        .bind(email)
        .execute(&self.pool)
        .await
        .map(drop)
    }
}

fn said(
    before: Option<Value>,
    after: Option<Value>,
    result: &str,
    action: &str,
) -> serde_json::Result<Recorded> {
    let rights = |held: Option<Value>| {
        held.map_or(
            Ok(Rights {
                console: false,
                roles: Vec::new(),
            }),
            serde_json::from_value,
        )
    };
    Ok(match (action, result) {
        ("staff.gone", _) => Recorded::Gone,
        (_, "succeeded") => Recorded::Known(rights(after)?),
        _ => Recorded::Unsettled {
            before: rights(before)?,
            asked: rights(after)?,
        },
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{said, Recorded};
    use crate::staff_accounts::account::Rights;

    fn rights(console: bool, roles: &[&str]) -> Rights {
        Rights {
            console,
            roles: roles.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn a_change_without_its_end_says_what_was_and_what_was_asked() -> serde_json::Result<()> {
        let before = json!({"console": true, "roles": ["Admin"], "data_roles": ["MASTER_ADMIN"]});
        let after = json!({"console": false, "roles": []});
        assert_eq!(
            said(
                Some(before.clone()),
                Some(after.clone()),
                "succeeded",
                "staff.deactivate"
            )?,
            Recorded::Known(rights(false, &[]))
        );
        for unknown in ["requested", "failed"] {
            assert_eq!(
                said(
                    Some(before.clone()),
                    Some(after.clone()),
                    unknown,
                    "staff.deactivate"
                )?,
                Recorded::Unsettled {
                    before: rights(true, &["Admin"]),
                    asked: rights(false, &[]),
                }
            );
        }
        assert_eq!(
            said(None, Some(after.clone()), "requested", "staff.invite")?,
            Recorded::Unsettled {
                before: rights(false, &[]),
                asked: rights(false, &[]),
            }
        );
        assert_eq!(
            said(None, Some(after), "succeeded", "staff.gone")?,
            Recorded::Gone
        );
        Ok(())
    }
}
