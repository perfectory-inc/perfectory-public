//! Staff accounts and their rights, changed at the console and kept in Zitadel alone.
//!
//! A change is three steps, because Zitadel and this database share no transaction: a row that it was asked, the change
//! in Zitadel, a row of how it ended. Without the first row nothing is changed; without the last, [`daily`] reads Zitadel
//! and writes it. One change at a time, and what a change is decided on is read after the others are held off.

mod account;
mod daily;
mod ledger;
mod zitadel;

use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

pub(crate) use account::StaffState;
pub(crate) use ledger::Actor;
pub use zitadel::StaffDirectorySettings;

use account::{is_admin, last_admin, last_master, Account, Rights, ADMIN};
pub use ledger::StaffAuditEvent;
use ledger::{Entry, Ledger, Outcome};
use zitadel::{Directory, Failure};

/// How long Zitadel takes a link's code (its defaults, `SecretGenerators.InviteCode` and `PasswordVerificationCode`).
const INVITE_LASTS: TimeDelta = TimeDelta::hours(72);
const PASSWORD_LINK_LASTS: TimeDelta = TimeDelta::hours(1);
/// The most rows of the record one call answers.
const PAGE: i64 = 500;

/// A role a staff member may hold and what the console calls it.
#[derive(Debug, Clone, Deserialize, serde::Serialize, utoipa::ToSchema)]
pub struct StaffRole {
    /// The role, as the staff login names it.
    pub key: String,
    /// What the console shows.
    pub display: String,
}

/// Why a change was not made.
#[derive(Debug)]
pub(crate) enum Refusal {
    /// Who asks is no working administrator.
    Forbidden,
    /// A field no change can have.
    Invalid,
    /// No such person among the staff.
    NotFound,
    /// Somebody changed the rights since they were read.
    Changed,
    /// It would leave nobody who may do this.
    LastAdmin,
    /// They work here already.
    AlreadyActive,
    /// They do not work here now, so they are invited, not helped to a password.
    NotActive,
    /// Zitadel or the record did not take it.
    Unavailable(String),
}

impl From<Failure> for Refusal {
    fn from(failure: Failure) -> Self {
        match &failure {
            Failure::Refused { code, .. } if code == "invalid_argument" => Self::Invalid,
            _ => Self::Unavailable(failure.to_string()),
        }
    }
}

impl From<anyhow::Error> for Refusal {
    fn from(error: anyhow::Error) -> Self {
        Self::Unavailable(format!("the record: {error}"))
    }
}

impl From<sqlx::Error> for Refusal {
    fn from(error: sqlx::Error) -> Self {
        Self::Unavailable(format!("the record: {error}"))
    }
}

/// What the console asks for.
#[derive(Debug, Clone)]
pub(crate) enum Change {
    Invite {
        email: String,
        name: String,
        roles: Vec<String>,
    },
    Roles {
        user_id: String,
        roles: Vec<String>,
        revision: String,
    },
    Name {
        user_id: String,
        name: String,
    },
    Deactivate {
        user_id: String,
    },
    PasswordLink {
        user_id: String,
    },
}

/// A person as the console lists them.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    pub user_id: String,
    /// None until an administrator wrote one.
    pub name: Option<String>,
    pub email: String,
    pub state: StaffState,
    pub roles: Vec<String>,
    pub revision: String,
    pub last_admin: bool,
}

/// A link that is shown once and written nowhere.
#[derive(Clone)]
pub(crate) struct Link {
    pub url: String,
    pub expires_at: DateTime<Utc>,
}

/// Which of an invitation's steps are done.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Steps {
    pub account: bool,
    pub roles: bool,
    pub console_access: bool,
}

/// What a change made.
#[derive(Clone)]
pub(crate) struct Done {
    pub account: Option<Listed>,
    pub steps: Steps,
    pub link: Option<Link>,
}

/// Staff accounts, over Zitadel and the record.
pub struct StaffAccounts {
    directory: Directory,
    ledger: Ledger,
    roles: Vec<StaffRole>,
}

impl StaffAccounts {
    /// Staff accounts of the Zitadel at `url` whose issuer is `issuer`, with their record in `pool`.
    ///
    /// # Errors
    /// The issuer names no host, or the list of roles cannot be read.
    pub fn new(
        url: &str,
        issuer: &str,
        platform_project: &str,
        settings: StaffDirectorySettings,
        pool: PgPool,
    ) -> anyhow::Result<Self> {
        #[derive(Deserialize)]
        struct Applications {
            roles: Vec<StaffRole>,
        }
        let listed: Applications = serde_json::from_str(include_str!(
            "../../../../config/member-applications.v1.json"
        ))?;
        Ok(Self {
            directory: Directory::new(url, issuer, platform_project, settings)?,
            ledger: Ledger::new(pool),
            roles: listed.roles,
        })
    }

    /// The roles a staff member may hold.
    pub(crate) fn roles(&self) -> &[StaffRole] {
        &self.roles
    }

    /// A page of the record from `since` on, and whether there is more after it.
    pub(crate) async fn told_since(
        &self,
        since: DateTime<Utc>,
    ) -> sqlx::Result<(Vec<StaffAuditEvent>, bool)> {
        let mut rows = self.ledger.since(since, PAGE + 1).await?;
        let page = usize::try_from(PAGE).unwrap_or(usize::MAX);
        let more = rows.len() > page;
        rows.truncate(page);
        Ok((rows, more))
    }

    /// Everybody of the staff, for a working administrator.
    pub(crate) async fn list(&self, actor: &Actor) -> Result<Vec<Listed>, Refusal> {
        let accounts = self.accounts_for(actor).await?;
        self.listed(&accounts).await
    }

    /// Everybody as Zitadel has them now, when `actor` is a working administrator among them.
    async fn accounts_for(&self, actor: &Actor) -> Result<Vec<Account>, Refusal> {
        let accounts = self.directory.accounts().await?;
        is_admin(&accounts, &actor.subject)
            .then_some(accounts)
            .ok_or(Refusal::Forbidden)
    }

    async fn listed(&self, accounts: &[Account]) -> Result<Vec<Listed>, Refusal> {
        let masters = self.ledger.masters().await?;
        let last = [last_admin(accounts), last_master(accounts, &masters)];
        let mut everybody = Vec::with_capacity(accounts.len());
        for account in accounts {
            everybody.push(Listed {
                user_id: account.user_id.clone(),
                name: self.directory.called(&account.user_id).await?,
                email: account.email.clone(),
                state: account.state(),
                roles: account.rights().roles,
                revision: account.revision(),
                last_admin: last.contains(&Some(account.user_id.as_str())),
            });
        }
        everybody
            .sort_by(|left, right| (&left.name, &left.user_id).cmp(&(&right.name, &right.user_id)));
        Ok(everybody)
    }

    /// The one person of `accounts` a change was about, as the console lists them.
    async fn one(&self, accounts: &[Account], user_id: &str) -> Result<Listed, Refusal> {
        let mut everybody = self.listed(accounts).await?;
        everybody.retain(|listed| listed.user_id == user_id);
        everybody.pop().ok_or(Refusal::NotFound)
    }

    /// When the person's password was last set, for them alone.
    pub(crate) async fn password_changed_at(
        &self,
        user_id: &str,
    ) -> Result<Option<DateTime<Utc>>, Refusal> {
        self.directory
            .password_changed_at(user_id)
            .await?
            .ok_or(Refusal::NotFound)
    }

    /// The names of `ids`, for anybody of the staff.
    pub(crate) async fn names(&self, ids: &[String]) -> Result<Vec<(String, String)>, Refusal> {
        Ok(self.directory.names(ids).await?)
    }

    /// Makes a change to its end, though the caller hangs up: half a change is worse than an unread answer.
    pub(crate) async fn change(
        self: &Arc<Self>,
        actor: Actor,
        change: Change,
        reason: String,
    ) -> Result<Done, Refusal> {
        let accounts = Arc::clone(self);
        tokio::spawn(async move { accounts.make(actor, change, reason).await })
            .await
            .map_err(|error| Refusal::Unavailable(error.to_string()))?
    }

    async fn make(&self, actor: Actor, change: Change, reason: String) -> Result<Done, Refusal> {
        let reason = one_line(&reason, 300)?;
        // Asked before the wait too: nobody else makes an administrator wait.
        self.accounts_for(&actor).await?;
        let _alone = self.ledger.alone().await?;
        let accounts = self.accounts_for(&actor).await?;
        // What was done past the console is told now: after this change the record would say the same as Zitadel.
        self.compare(&accounts).await?;
        match change {
            Change::Invite { email, name, roles } => {
                let roles = self.known(roles)?;
                self.invite(&accounts, actor, reason, (&email, &name), roles)
                    .await
            }
            Change::Roles {
                user_id,
                roles,
                revision,
            } => {
                let account = found(&accounts, &user_id)?;
                let roles = self.known(roles)?;
                if account.state() == StaffState::Inactive {
                    return Err(Refusal::NotActive);
                }
                if account.revision() != revision {
                    return Err(Refusal::Changed);
                }
                if last_admin(&accounts) == Some(user_id.as_str())
                    && !roles.iter().any(|role| role == ADMIN)
                {
                    return Err(Refusal::LastAdmin);
                }
                self.set_roles(account, actor, reason, roles).await
            }
            Change::Name { user_id, name } => {
                let account = found(&accounts, &user_id)?;
                self.rename(account, actor, reason, one_line(&name, 100)?)
                    .await
            }
            Change::Deactivate { user_id } => {
                let account = found(&accounts, &user_id)?;
                let masters = self.ledger.masters().await?;
                let last = Some(user_id.as_str());
                if last_admin(&accounts) == last || last_master(&accounts, &masters) == last {
                    return Err(Refusal::LastAdmin);
                }
                self.deactivate(account, actor, reason).await
            }
            Change::PasswordLink { user_id } => {
                let account = found(&accounts, &user_id)?;
                if account.state() != StaffState::Active {
                    return Err(Refusal::NotActive);
                }
                self.may_open(&actor, &user_id).await?;
                self.link_to_a_new_password(account, actor, reason).await
            }
        }
    }

    /// Whether `actor` may let in who holds `user_id`. Whoever may not give the data roles does not reach them by another's
    /// account either: every change that opens one asks here.
    async fn may_open(&self, actor: &Actor, user_id: &str) -> Result<(), Refusal> {
        let holds_data = !self.ledger.data_roles(user_id).await?.is_empty();
        if holds_data && !self.ledger.masters().await?.contains(&actor.subject) {
            return Err(Refusal::Forbidden);
        }
        Ok(())
    }

    /// `roles` in one order and once each, when every one is a role there is.
    fn known(&self, mut roles: Vec<String>) -> Result<Vec<String>, Refusal> {
        roles.sort();
        roles.dedup();
        let known = |role: &String| self.roles.iter().any(|one| one.key == *role);
        roles
            .iter()
            .all(known)
            .then_some(roles)
            .ok_or(Refusal::Invalid)
    }

    /// Lets a person in, new or back, with exactly these roles. Asked again, it does what is not done yet.
    async fn invite(
        &self,
        accounts: &[Account],
        actor: Actor,
        reason: String,
        (email, name): (&str, &str),
        roles: Vec<String>,
    ) -> Result<Done, Refusal> {
        let (email, name) = (address(email)?, one_line(name, 100)?);
        let there = accounts
            .iter()
            .find(|account| account.email.to_lowercase() == email);
        if there.is_some_and(|account| account.state() == StaffState::Active) {
            return Err(Refusal::AlreadyActive);
        }
        if let Some(there) = there {
            self.may_open(&actor, &there.user_id).await?;
        }
        let account = there.cloned().unwrap_or_else(|| Account {
            user_id: new_number(),
            email,
            enabled: true,
            can_sign_in: false,
            access: None,
            platform: None,
        });
        let asked = Rights {
            console: true,
            roles,
        };
        let before = match there {
            Some(there) => Some(self.named_now(there).await?),
            None => None,
        };
        let entry = Entry {
            before,
            after: Some(named(&asked, Some(&name))),
            ..entry(actor, "staff.invite", "create", &account, &asked, reason)
        };
        self.ledger.append(&entry, Outcome::Requested).await?;
        let mut steps = Steps::default();
        let made = self
            .let_in(&account, there.is_none(), &name, &asked, &mut steps)
            .await;
        self.end(&entry, made.as_ref().err()).await;
        match made {
            Ok((listed, link)) => Ok(Done {
                account: Some(listed),
                steps,
                link,
            }),
            // The account is there: the console shows what is done, and the same invitation does the rest.
            Err(refusal) if steps.account => {
                tracing::error!(account = %account.user_id, ?refusal, "a staff member is let in by half");
                let accounts = self.directory.accounts().await?;
                Ok(Done {
                    account: Some(self.one(&accounts, &account.user_id).await?),
                    steps,
                    link: None,
                })
            }
            Err(refusal) => Err(refusal),
        }
    }

    async fn let_in(
        &self,
        account: &Account,
        new: bool,
        name: &str,
        asked: &Rights,
        steps: &mut Steps,
    ) -> Result<(Listed, Option<Link>), Refusal> {
        let user_id = &account.user_id;
        if new {
            self.directory.create(user_id, &account.email, name).await?;
        }
        self.directory.call(user_id, name).await?;
        self.ledger.enroll(user_id, &account.email).await?;
        steps.account = true;
        // The roles first: switched on, the account holds what was chosen now and nothing it held before.
        self.directory.give(account, &asked.roles).await?;
        steps.roles = true;
        self.directory.open_console(account).await?;
        self.directory.enable(account, true).await?;
        steps.console_access = true;
        let accounts = self
            .directory
            .seen(user_id, |account| account.rights() == *asked)
            .await?;
        let listed = self.one(&accounts, user_id).await?;
        if listed.state == StaffState::Active {
            return Ok((listed, None));
        }
        let url = self.directory.invite_link(user_id).await?;
        let link = Link {
            url,
            expires_at: Utc::now() + INVITE_LASTS,
        };
        Ok((listed, Some(link)))
    }

    async fn set_roles(
        &self,
        account: &Account,
        actor: Actor,
        reason: String,
        roles: Vec<String>,
    ) -> Result<Done, Refusal> {
        let asked = Rights {
            console: account.rights().console,
            roles,
        };
        let entry = entry(actor, "staff.roles", "modify", account, &asked, reason);
        self.recorded(&entry, async {
            self.directory.give(account, &asked.roles).await?;
            let accounts = self
                .directory
                .seen(&account.user_id, |account| account.rights() == asked)
                .await?;
            Ok(Done {
                account: Some(self.one(&accounts, &account.user_id).await?),
                steps: Steps::default(),
                link: None,
            })
        })
        .await
    }

    /// What the person holds and is called now, as the record keeps it.
    async fn named_now(&self, account: &Account) -> Result<serde_json::Value, Refusal> {
        let name = self.directory.called(&account.user_id).await?;
        Ok(named(&account.rights(), name.as_deref()))
    }

    /// Gives the person a name, the first or another: what their tokens and the console call them from then on.
    async fn rename(
        &self,
        account: &Account,
        actor: Actor,
        reason: String,
        name: String,
    ) -> Result<Done, Refusal> {
        let rights = account.rights();
        let entry = Entry {
            before: Some(self.named_now(account).await?),
            after: Some(named(&rights, Some(&name))),
            ..entry(actor, "staff.name", "modify", account, &rights, reason)
        };
        self.recorded(&entry, async {
            self.directory.call(&account.user_id, &name).await?;
            let accounts = self.directory.accounts().await?;
            Ok(Done {
                account: Some(self.one(&accounts, &account.user_id).await?),
                steps: Steps::default(),
                link: None,
            })
        })
        .await
    }

    /// Shuts every door at once: both grants, the data roles, then the account.
    async fn deactivate(
        &self,
        account: &Account,
        actor: Actor,
        reason: String,
    ) -> Result<Done, Refusal> {
        let asked = Rights {
            console: false,
            roles: Vec::new(),
        };
        let data_roles = self.ledger.data_roles(&account.user_id).await?;
        let mut before = json!(account.rights());
        before["data_roles"] = json!(data_roles);
        let entry = Entry {
            before: Some(before),
            ..entry(actor, "staff.deactivate", "remove", account, &asked, reason)
        };
        self.recorded(&entry, async {
            self.directory.shut_console(account).await?;
            self.directory.give(account, &[]).await?;
            self.ledger.take_data_roles(&account.user_id).await?;
            self.directory.enable(account, false).await?;
            let accounts = self
                .directory
                .seen(&account.user_id, |account| {
                    !account.enabled && account.rights() == asked
                })
                .await?;
            Ok(Done {
                account: Some(self.one(&accounts, &account.user_id).await?),
                steps: Steps::default(),
                link: None,
            })
        })
        .await
    }

    async fn link_to_a_new_password(
        &self,
        account: &Account,
        actor: Actor,
        reason: String,
    ) -> Result<Done, Refusal> {
        let rights = account.rights();
        let entry = Entry {
            // It changes no right, so it says none: the newest row that does is still the account's.
            before: None,
            after: None,
            ..entry(
                actor,
                "staff.password_link",
                "execute",
                account,
                &rights,
                reason,
            )
        };
        self.recorded(&entry, async {
            let url = self.directory.password_link(&account.user_id).await?;
            Ok(Done {
                account: None,
                steps: Steps::default(),
                link: Some(Link {
                    url,
                    expires_at: Utc::now() + PASSWORD_LINK_LASTS,
                }),
            })
        })
        .await
    }

    /// `work` between its two rows. The first unwritten, nothing is done.
    async fn recorded(
        &self,
        entry: &Entry,
        work: impl std::future::Future<Output = Result<Done, Refusal>> + Send,
    ) -> Result<Done, Refusal> {
        self.ledger.append(entry, Outcome::Requested).await?;
        let made = work.await;
        self.end(entry, made.as_ref().err()).await;
        made
    }

    async fn end(&self, entry: &Entry, failed: Option<&Refusal>) {
        let error = failed.map(|refusal| format!("{refusal:?}"));
        let outcome = error.as_deref().map_or(Outcome::Succeeded, Outcome::Failed);
        if let Err(error) = self.ledger.append(entry, outcome).await {
            tracing::error!(change_id = %entry.change_id, %error, "a change of staff rights has no end in its record; the daily look writes it");
        }
    }
}

fn entry(
    actor: Actor,
    action: &'static str,
    operation: &'static str,
    account: &Account,
    asked: &Rights,
    reason: String,
) -> Entry {
    Entry {
        change_id: Uuid::now_v7(),
        actor: Some(actor),
        action,
        operation,
        account: account.user_id.clone(),
        before: Some(json!(account.rights())),
        after: Some(json!(asked)),
        reason,
    }
}

/// `rights` as the record keeps them, with the person's name beside.
fn named(rights: &Rights, name: Option<&str>) -> serde_json::Value {
    let mut told = json!(rights);
    told["name"] = json!(name);
    told
}

fn found<'a>(accounts: &'a [Account], user_id: &str) -> Result<&'a Account, Refusal> {
    accounts
        .iter()
        .find(|account| account.user_id == user_id)
        .ok_or(Refusal::NotFound)
}

/// A new account's number, chosen here so that the row that asks for it can name it.
fn new_number() -> String {
    // The time and 32 of the random bits: fewer digits than Zitadel's own ids may have, in the order they were made.
    (Uuid::now_v7().as_u128() >> 28).to_string()
}

fn one_line(text: &str, most: usize) -> Result<String, Refusal> {
    let text = text.trim();
    let fits = (1..=most).contains(&text.chars().count()) && !text.chars().any(char::is_control);
    fits.then(|| text.to_owned()).ok_or(Refusal::Invalid)
}

fn address(email: &str) -> Result<String, Refusal> {
    let email = one_line(email, 200)?.to_lowercase();
    let whole = email.split_once('@').is_some_and(|(who, host)| {
        !who.is_empty() && host.contains('.') && !host.contains('@') && !email.contains(' ')
    });
    whole.then_some(email).ok_or(Refusal::Invalid)
}

#[cfg(test)]
mod tests {
    use super::{address, new_number, one_line};

    #[test]
    fn a_new_number_is_one_the_configuration_takes_as_a_user_id() {
        let (first, second) = (new_number(), new_number());
        assert_ne!(first, second);
        assert!((6..=32).contains(&first.len()), "{first}");
        assert!(first.chars().all(|digit| digit.is_ascii_digit()));
    }

    #[test]
    fn a_reason_and_an_address_are_one_line_each() {
        assert_eq!(
            one_line("  부탁받음 ", 300).ok().as_deref(),
            Some("부탁받음")
        );
        for refused in ["", "  ", "둘\n줄", &"가".repeat(301)] {
            assert!(one_line(refused, 300).is_err(), "{refused:?}");
        }
        assert_eq!(
            address(" New.Staff@Example.invalid ").ok().as_deref(),
            Some("new.staff@example.invalid")
        );
        for refused in [
            "staff",
            "@example.invalid",
            "a@b@c.invalid",
            "a b@c.invalid",
            "a@localhost",
        ] {
            assert!(address(refused).is_err(), "{refused}");
        }
    }
}
