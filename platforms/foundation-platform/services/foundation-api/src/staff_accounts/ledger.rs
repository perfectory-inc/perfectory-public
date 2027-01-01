//! The record of every right given and taken: the platform's audit record, `audit.event`, as source `identity`.

use std::collections::BTreeMap;
use std::sync::Arc;

use catalog_application::ports::{AuditAppend, AuditEventStore as _};
use catalog_infrastructure::PgAuditEventStore;
use chrono::{DateTime, Utc};
use foundation_shared_kernel::{AuditChangeId, AuditEventId};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use tokio::sync::{Mutex, OwnedMutexGuard};

use super::account::Rights;

const SOURCE: &str = "identity";

/// One change of staff accounts at a time, over every copy of this program.
const ONE_AT_A_TIME: i64 = 0x5354_4146_4652_4754;

/// Who does something: a staff member by their number at the login server, and the request they ask it in.
#[derive(Debug, Clone)]
pub struct Actor {
    pub number: String,
    pub request: Option<String>,
}

/// What is done to one account, from its asking to its end: two rows of one `change_id`.
#[derive(Debug, Clone)]
pub struct Entry {
    pub change_id: AuditChangeId,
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

/// The record.
pub struct Ledger {
    pool: PgPool,
    events: PgAuditEventStore,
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
            events: PgAuditEventStore::new(pool.clone()),
            pool,
            turn: Arc::default(),
        }
    }

    /// Holds every other change off until the answer is dropped.
    pub async fn alone(&self) -> anyhow::Result<Alone> {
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

    pub async fn append(&self, entry: &Entry, outcome: Outcome<'_>) -> anyhow::Result<()> {
        let (result, error) = match outcome {
            Outcome::Requested => ("requested", None),
            Outcome::Succeeded => ("succeeded", None),
            Outcome::Failed(error) => ("failed", Some(error.chars().take(1000).collect())),
        };
        let event_id = AuditEventId::now_v7();
        let (number, request) = entry
            .actor
            .clone()
            .map(|actor| (actor.number, actor.request))
            .unzip();
        self.write(&AuditAppend {
            event_id,
            occurred_at: Utc::now(),
            source: SOURCE.to_owned(),
            source_event_id: event_id.to_string(),
            action: entry.action.to_owned(),
            operation: entry.operation.to_owned(),
            actor_kind: if number.is_some() { "staff" } else { "system" }.to_owned(),
            actor_subject: number,
            object_type: "staff_account".to_owned(),
            object_id: entry.account.clone(),
            before: entry.before.clone(),
            after: entry.after.clone(),
            reason: Some(entry.reason.clone()),
            applied_via: None,
            result: result.to_owned(),
            error,
            change_id: Some(entry.change_id),
            request_id: request.flatten(),
        })
        .await
    }

    async fn write(&self, event: &AuditAppend) -> anyhow::Result<()> {
        self.events.append(event).await?;
        Ok(())
    }

    /// What each account's newest row about its rights says. One of a password link holds an address alone.
    pub async fn recorded(&self) -> anyhow::Result<BTreeMap<String, Recorded>> {
        let rows: Vec<Newest> = sqlx::query_as(
            "SELECT DISTINCT ON (object_id) object_id, before, after, result, action
             FROM audit.event
             WHERE source = 'identity' AND object_type = 'staff_account' AND after ? 'console'
             ORDER BY object_id, seq DESC",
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
    pub async fn links(
        &self,
        since: DateTime<Utc>,
    ) -> anyhow::Result<Vec<(String, DateTime<Utc>)>> {
        Ok(sqlx::query_as(
            "SELECT object_id, occurred_at FROM audit.event
             WHERE source = 'identity' AND object_type = 'staff_account' AND action = 'staff.password_link'
               AND result = 'requested' AND occurred_at >= $1",
        )
        .bind(since)
        .fetch_all(&self.pool)
        .await?)
    }

    /// When the record was last held against Zitadel.
    pub async fn last_look(&self) -> anyhow::Result<Option<DateTime<Utc>>> {
        Ok(sqlx::query_scalar(
            "SELECT occurred_at FROM audit.event
             WHERE source = 'identity' AND object_type = 'staff_accounts' AND object_id = 'all'
               AND action = 'staff.compared'
             ORDER BY seq DESC LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?)
    }

    /// Whether rows this database had lost were put back from the record's copy since `last`: it is an earlier database, and
    /// Zitadel's beside it is as old.
    pub async fn put_back_since(&self, last: DateTime<Utc>) -> anyhow::Result<bool> {
        Ok(
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM audit.chain_move WHERE moved_at > $1)")
                .bind(last)
                .fetch_one(&self.pool)
                .await?,
        )
    }

    /// Writes that the record was held against Zitadel: how many accounts, and how many of them differed.
    pub async fn looked(&self, accounts: usize, differed: usize) -> anyhow::Result<()> {
        let event_id = AuditEventId::now_v7();
        self.write(&AuditAppend {
            event_id,
            occurred_at: Utc::now(),
            source: SOURCE.to_owned(),
            source_event_id: event_id.to_string(),
            action: "staff.compared".to_owned(),
            operation: "access".to_owned(),
            actor_kind: "system".to_owned(),
            actor_subject: None,
            object_type: "staff_accounts".to_owned(),
            object_id: "all".to_owned(),
            before: None,
            after: Some(json!({"accounts": accounts, "differed": differed})),
            reason: Some("하루 한 번 권한과 기록을 견준다".to_owned()),
            applied_via: None,
            result: "succeeded".to_owned(),
            error: None,
            change_id: Some(AuditChangeId::new(event_id.as_uuid())),
            request_id: None,
        })
        .await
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
    use chrono::DateTime;
    use foundation_disposable_database::{login, run_in_production_database, TestResult};
    use foundation_shared_kernel::AuditChangeId;
    use serde_json::json;

    use super::{said, Actor, Entry, Ledger, Outcome, Recorded};
    use crate::staff_accounts::account::Rights;

    fn rights(console: bool, roles: &[&str]) -> Rights {
        Rights {
            console,
            roles: roles.iter().map(ToString::to_string).collect(),
        }
    }

    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_link_to_a_new_password_leaves_the_rights_as_recorded() -> TestResult {
        run_in_production_database("staff_ledger", |admin| async move {
            let ledger = Ledger::new(login(&admin, "foundation_staff").await?);
            let held = rights(true, &["Operator"]);
            for (action, operation, after) in [
                ("staff.roles", "modify", Some(json!(held))),
                ("staff.password_link", "execute", None),
            ] {
                let entry = Entry {
                    change_id: AuditChangeId::now_v7(),
                    actor: Some(Actor {
                        number: "900000000000000001".to_owned(),
                        request: None,
                    }),
                    action,
                    operation,
                    account: "900000000000000002".to_owned(),
                    before: None,
                    after,
                    reason: "합성".to_owned(),
                };
                ledger.append(&entry, Outcome::Succeeded).await?;
            }
            let recorded: Vec<_> = ledger.recorded().await?.into_values().collect();
            assert_eq!(recorded, [Recorded::Known(held)]);
            // A record that never lost a row was never put back.
            assert!(!ledger.put_back_since(DateTime::UNIX_EPOCH).await?);
            Ok(())
        })
        .await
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
