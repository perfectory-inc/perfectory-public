//! What was done to staff accounts past the console, found by holding Zitadel against the record.
//!
//! The rights are held against it before every change and once a day; who set a password, once a day. A difference is an
//! error in the log, which the staff log's alarm carries on. After the database was put back to an earlier time, what was
//! taken since is held again: the first look takes it away as the record says.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use foundation_shared_kernel::AuditChangeId;
use serde_json::json;

use super::account::{last_admin, Account, Rights};
use super::ledger::{Entry, Outcome, Recorded};
use super::zitadel::Event;
use super::{Refusal, StaffAccounts};
use crate::roles::ADMIN;

const DAY: TimeDelta = TimeDelta::hours(24);
/// How long after a look that failed the next one is.
const AGAIN: std::time::Duration = std::time::Duration::from_mins(5);
/// How far a row of the record and Zitadel's own time of one call may be apart.
const APART: TimeDelta = TimeDelta::minutes(2);

const PASSWORD_SET: &str = "user.human.password.changed";
const PASSWORD_CODE: &str = "user.human.password.code.added";

/// What the record and Zitadel say of one account together.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Same,
    /// A change whose end was not known, and what Zitadel holds is within it.
    Settled,
    Different,
}

fn verdict(recorded: Option<&Recorded>, held: &Rights) -> Verdict {
    match recorded {
        Some(Recorded::Known(rights)) if rights == held => Verdict::Same,
        Some(Recorded::Unsettled { before, asked }) => {
            let console = [before.console, asked.console].contains(&held.console);
            let within = |role: &String| before.roles.contains(role) || asked.roles.contains(role);
            if console && held.roles.iter().all(within) {
                Verdict::Settled
            } else {
                Verdict::Different
            }
        }
        _ => Verdict::Different,
    }
}

/// The first account that holds more than the record says it does, or than was asked last, and what is left of it. The last
/// working administrator is left to a person: without one nobody could give a right.
fn beyond<'a>(
    accounts: &'a [Account],
    recorded: &BTreeMap<String, Recorded>,
) -> Option<(&'a Account, Rights)> {
    accounts.iter().find_map(|account| {
        let nothing = Rights {
            console: false,
            roles: Vec::new(),
        };
        let said = match recorded.get(&account.user_id)? {
            Recorded::Known(rights) | Recorded::Unsettled { asked: rights, .. } => rights,
            Recorded::Gone => &nothing,
        };
        let held = account.rights();
        let left = Rights {
            console: held.console && said.console,
            roles: held
                .roles
                .iter()
                .filter(|role| said.roles.contains(role))
                .cloned()
                .collect(),
        };
        let works = left.console && left.roles.iter().any(|role| role == ADMIN);
        let last = last_admin(accounts) == Some(account.user_id.as_str());
        (left != held && (works || !last)).then_some((account, left))
    })
}

/// The lines of `history` since `since` that nobody here did: a password set by neither the login pages nor the person,
/// and a link's code this program's key made without a row that asks for it.
fn strange<'a>(
    history: &'a [Event],
    since: DateTime<Utc>,
    setters: [&str; 2],
    key: &str,
    asked: &[DateTime<Utc>],
) -> Vec<&'a Event> {
    history
        .iter()
        .filter(|event| event.at >= since)
        .filter(|event| match event.kind.trim_start_matches("EventTypes.") {
            PASSWORD_SET => !setters.contains(&event.by.as_str()),
            PASSWORD_CODE => {
                event.by == key && !asked.iter().any(|at| (event.at - at).abs() <= APART)
            }
            _ => false,
        })
        .collect()
}

impl StaffAccounts {
    /// Looks once a day for as long as the program runs, from a day after the last look, whichever copy made it.
    pub async fn look_daily(self: Arc<Self>) {
        loop {
            let wait = match self.look_when_due().await {
                Ok(wait) => wait,
                Err(refusal) => {
                    tracing::error!(cause = ?refusal, "staff rights were not held against their record");
                    AGAIN
                }
            };
            tokio::time::sleep(wait).await;
        }
    }

    /// Looks when a day has passed, and answers how long until the next.
    async fn look_when_due(&self) -> Result<std::time::Duration, Refusal> {
        let _alone = self.ledger.alone().await?;
        let last = self.ledger.last_look().await?;
        let put_back = self.take_again_if_put_back(last).await?;
        let left = last.map_or(TimeDelta::zero(), |last| last + DAY - Utc::now());
        if let (false, Ok(left)) = (put_back, left.to_std()) {
            if !left.is_zero() {
                return Ok(left);
            }
        }
        let accounts = self.directory.accounts().await?;
        let mut differed = self.compare(&accounts).await?;
        // The first look has no last one: a day back, as every other.
        let since = last.unwrap_or_else(|| Utc::now() - DAY) - APART;
        differed += self.passwords(&accounts, since).await?;
        self.ledger.looked(accounts.len(), differed).await?;
        tracing::info!(
            accounts = accounts.len(),
            differed,
            "staff rights held against their record"
        );
        DAY.to_std()
            .map_err(|error| Refusal::Unavailable(error.to_string()))
    }

    /// Takes every right away that the record says was taken, or never given, when the database was put back since the
    /// `last` look. Whether it was.
    pub(super) async fn take_again_if_put_back(
        &self,
        last: Option<DateTime<Utc>>,
    ) -> Result<bool, Refusal> {
        let Some(last) = last else {
            return Ok(false);
        };
        if !self.ledger.put_back_since(last).await? {
            return Ok(false);
        }
        let mut recorded = self.ledger.recorded().await?;
        let mut failed = None;
        loop {
            let accounts = self.directory.accounts().await?;
            let Some((account, left)) = beyond(&accounts, &recorded) else {
                return failed.map_or(Ok(true), Err);
            };
            tracing::warn!(account = %account.user_id, said = ?recorded.get(&account.user_id), ?left, "a right that was taken before the database was put back is taken again");
            let reason = "되살린 뒤 기록대로 다시 거둠".to_owned();
            let taken = if left.console {
                self.set_roles(account, None, reason, left.roles).await
            } else {
                self.deactivate(account, None, reason).await
            };
            // One that cannot be taken keeps nobody else's.
            if let Err(refusal) = taken {
                tracing::error!(account = %account.user_id, cause = ?refusal, "a right was not taken again");
                failed = Some(refusal);
            }
            recorded.remove(&account.user_id);
        }
    }

    /// Holds every account's rights against the record and answers how many differ. The first time, it writes them down;
    /// a change without an end gets one.
    pub(super) async fn compare(&self, accounts: &[Account]) -> Result<usize, Refusal> {
        let mut recorded = self.ledger.recorded().await?;
        let first = recorded.is_empty();
        let mut differed = 0;
        for account in accounts {
            let (known, held) = (recorded.remove(&account.user_id), account.rights());
            match verdict(known.as_ref(), &held) {
                Verdict::Same => {}
                Verdict::Different if !first => {
                    differed += 1;
                    tracing::error!(account = %account.user_id, ?known, ?held, "staff rights differ from their record");
                }
                Verdict::Different => {
                    let reason = "기록을 시작할 때 가진 권한";
                    self.write("staff.baseline", "access", &account.user_id, &held, reason)
                        .await?;
                }
                Verdict::Settled => {
                    let reason = "끝을 적지 못한 바꾸기를 Zitadel 을 읽어 채움";
                    self.write("staff.settled", "access", &account.user_id, &held, reason)
                        .await?;
                }
            }
        }
        for (account, known) in recorded {
            if known == Recorded::Gone || never_was(&known) {
                continue;
            }
            differed += 1;
            tracing::error!(%account, ?known, "a staff account in the record is not in Zitadel");
            let nothing = Rights {
                console: false,
                roles: Vec::new(),
            };
            let reason = "Zitadel 에 계정이 없음";
            self.write("staff.gone", "remove", &account, &nothing, reason)
                .await?;
        }
        Ok(differed)
    }

    async fn passwords(
        &self,
        accounts: &[Account],
        since: DateTime<Utc>,
    ) -> Result<usize, Refusal> {
        let mut asked: BTreeMap<String, Vec<DateTime<Utc>>> = BTreeMap::new();
        for (account, at) in self.ledger.links(since - APART).await? {
            asked.entry(account).or_default().push(at);
        }
        let settings = &self.directory.settings;
        let mut found = 0;
        for account in accounts {
            let history = self.directory.history(&account.user_id, since).await?;
            let asked = asked.get(&account.user_id).map_or(&[][..], Vec::as_slice);
            let setters = [settings.login_pages.as_str(), account.user_id.as_str()];
            for event in strange(&history, since, setters, &settings.user, asked) {
                found += 1;
                tracing::error!(account = %account.user_id, kind = %event.kind, by = %event.by, at = %event.at, "a staff password was set past the login pages");
            }
        }
        Ok(found)
    }

    async fn write(
        &self,
        action: &'static str,
        operation: &'static str,
        account: &str,
        held: &Rights,
        reason: &str,
    ) -> Result<(), Refusal> {
        let entry = Entry {
            change_id: AuditChangeId::now_v7(),
            actor: None,
            action,
            operation,
            account: account.to_owned(),
            before: None,
            after: Some(json!(held)),
            reason: reason.to_owned(),
        };
        Ok(self.ledger.append(&entry, Outcome::Succeeded).await?)
    }
}

/// An invitation that made no account: it held nothing before, and Zitadel never had it.
const fn never_was(known: &Recorded) -> bool {
    matches!(known, Recorded::Unsettled { before, .. } if !before.console && before.roles.is_empty())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chrono::{DateTime, TimeDelta, Utc};

    use super::{beyond, strange, verdict, Verdict, PASSWORD_CODE, PASSWORD_SET};
    use crate::staff_accounts::account::tests::person;
    use crate::staff_accounts::account::Rights;
    use crate::staff_accounts::ledger::Recorded;
    use crate::staff_accounts::zitadel::Event;

    fn rights(console: bool, roles: &[&str]) -> Rights {
        Rights {
            console,
            roles: roles.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn rights_nobody_recorded_are_a_difference() {
        let held = rights(true, &["Admin"]);
        assert_eq!(
            verdict(Some(&Recorded::Known(held.clone())), &held),
            Verdict::Same
        );
        for recorded in [
            None,
            Some(Recorded::Gone),
            Some(Recorded::Known(rights(true, &["Operator"]))),
            Some(Recorded::Known(rights(false, &["Admin"]))),
        ] {
            assert_eq!(verdict(recorded.as_ref(), &held), Verdict::Different);
        }
    }

    #[test]
    fn half_a_change_is_settled_and_more_than_was_asked_is_a_difference() {
        let unsettled = Recorded::Unsettled {
            before: rights(true, &["Admin"]),
            asked: rights(false, &["Operator"]),
        };
        for within in [
            rights(true, &["Admin"]),
            rights(false, &["Admin"]),
            rights(false, &["Operator"]),
            rights(true, &[]),
        ] {
            assert_eq!(verdict(Some(&unsettled), &within), Verdict::Settled);
        }
        let more = rights(true, &["Admin", "BrokerVerifier"]);
        assert_eq!(verdict(Some(&unsettled), &more), Verdict::Different);
    }

    #[test]
    fn what_was_taken_is_taken_again_but_not_the_last_administrator() {
        let accounts = [
            person("1", &["Admin"]),
            person("2", &["Admin", "Operator"]),
            person("3", &["Operator"]),
            person("4", &["Operator"]),
        ];
        let said = |rights: &[(&str, Recorded)]| -> BTreeMap<String, Recorded> {
            rights
                .iter()
                .map(|(account, recorded)| ((*account).to_owned(), recorded.clone()))
                .collect()
        };
        let mut recorded = said(&[
            ("1", Recorded::Known(rights(true, &["Admin", "Operator"]))),
            ("2", Recorded::Known(rights(true, &["Operator"]))),
            ("3", Recorded::Gone),
            (
                "4",
                Recorded::Unsettled {
                    before: rights(true, &["Operator"]),
                    asked: rights(false, &[]),
                },
            ),
        ]);
        // The first holds less than the record says: a difference, and nothing to take.
        for (number, left) in [
            ("2", rights(true, &["Operator"])),
            ("3", rights(false, &[])),
            ("4", rights(false, &[])),
        ] {
            let found = beyond(&accounts, &recorded)
                .map(|(account, left)| (account.user_id.as_str(), left));
            assert_eq!(found, Some((number, left)));
            recorded.remove(number);
        }
        // An account the record never names is told as a difference.
        assert_eq!(beyond(&accounts, &recorded), None);
        // Alone, an administrator stays though the record took it from them.
        recorded.insert("1".to_owned(), Recorded::Known(rights(false, &[])));
        assert_eq!(beyond(&accounts[..1], &recorded), None);
    }

    #[test]
    fn a_password_is_set_at_the_login_pages_and_a_code_is_asked_for() {
        let now: DateTime<Utc> = Utc::now();
        let event = |kind: &str, by: &str, ago: i64| Event {
            at: now - TimeDelta::minutes(ago),
            kind: format!("EventTypes.{kind}"),
            by: by.to_owned(),
        };
        let history = [
            event(PASSWORD_SET, "login", 5),
            event(PASSWORD_SET, "person", 6),
            event(PASSWORD_SET, "key", 7),
            event(PASSWORD_SET, "other", 8),
            event(PASSWORD_SET, "key", 90),
            event(PASSWORD_CODE, "key", 10),
            event(PASSWORD_CODE, "key", 20),
            event(PASSWORD_CODE, "login", 30),
            event("user.human.email.verified", "key", 5),
        ];
        let since = now - TimeDelta::minutes(60);
        let asked = [now - TimeDelta::minutes(11)];
        let found = strange(&history, since, ["login", "person"], "key", &asked);
        assert_eq!(found, [&history[2], &history[3], &history[6]]);
    }
}
