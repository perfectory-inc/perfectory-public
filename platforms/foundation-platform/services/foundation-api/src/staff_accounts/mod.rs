//! Staff accounts and their rights, changed at the console and kept in Zitadel alone.
//!
//! A change is three steps, because Zitadel and the audit record share no transaction: a row that it was asked, the change
//! in Zitadel, a row of how it ended. Without the first row nothing is changed; without the last, [`daily`] reads Zitadel
//! and writes it. One change at a time, and what a change is decided on is read after the others are held off.

mod account;
mod daily;
mod ledger;
mod zitadel;

use std::sync::Arc;

use anyhow::anyhow;
use chrono::{DateTime, TimeDelta, Utc};
use foundation_shared_kernel::{settings::non_blank, staff_address, AuditChangeId};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

pub use account::StaffState;
pub use ledger::Actor;

use crate::roles::{self, ADMIN};
use account::{is_admin, last_admin, Account, Rights};
use ledger::{Entry, Ledger, Outcome};
use zitadel::{Directory, Failure};

/// How long Zitadel takes a link's code (its defaults, `SecretGenerators.InviteCode` and `PasswordVerificationCode`).
const INVITE_LASTS: TimeDelta = TimeDelta::hours(72);
const PASSWORD_LINK_LASTS: TimeDelta = TimeDelta::hours(1);

/// Where staff accounts are kept, and this service's one key to them, which this module alone reads.
#[derive(clap::Args)]
pub struct StaffAccountsSettings {
    /// Zitadel's own address, inside.
    #[arg(long = "zitadel-internal-url", env = "FOUNDATION_PLATFORM_ZITADEL_INTERNAL_URL", value_parser = non_blank)]
    zitadel: String,
    /// What the identity configuration wrote for this service (`infra/identity-zitadel` output `staff_rights`).
    #[arg(long = "staff-directory", env = "FOUNDATION_PLATFORM_STAFF_DIRECTORY", hide_env_values = true, value_parser = non_blank)]
    directory: String,
}

/// Why a change was not made.
#[derive(Debug)]
pub enum Refusal {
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
        Self::Unavailable(format!("the record: {error:#}"))
    }
}

/// What the console asks for.
#[derive(Debug, Clone)]
pub enum Change {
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
pub struct Listed {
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
pub struct Link {
    pub url: String,
    pub expires_at: DateTime<Utc>,
}

/// Which of an invitation's steps are done.
#[derive(Debug, Clone, Copy, Default)]
pub struct Steps {
    pub account: bool,
    pub roles: bool,
    pub console_access: bool,
}

/// What a change made.
#[derive(Clone)]
pub struct Done {
    pub account: Option<Listed>,
    pub steps: Steps,
    pub link: Option<Link>,
}

/// Staff accounts, over Zitadel and the record.
pub struct StaffAccounts {
    directory: Directory,
    ledger: Ledger,
}

impl StaffAccounts {
    /// Staff accounts of the Zitadel whose issuer is `issuer`, with their record in `pool`; `project` holds their roles.
    ///
    /// # Errors
    /// The key does not read, or the issuer names no host.
    pub fn new(
        settings: &StaffAccountsSettings,
        issuer: &str,
        project: &str,
        pool: PgPool,
    ) -> anyhow::Result<Self> {
        // What failed to read is not said: its error would quote the key.
        let key = serde_json::from_str(&settings.directory)
            .map_err(|_| anyhow!("the staff directory's key does not read"))?;
        Ok(Self {
            directory: Directory::new(&settings.zitadel, issuer, project, key)?,
            ledger: Ledger::new(pool),
        })
    }

    /// Everybody of the staff, for a working administrator.
    pub async fn list(&self, actor: &Actor) -> Result<Vec<Listed>, Refusal> {
        let accounts = self.accounts_for(actor).await?;
        self.listed(&accounts).await
    }

    /// Everybody as Zitadel has them now, when `actor` is a working administrator among them.
    async fn accounts_for(&self, actor: &Actor) -> Result<Vec<Account>, Refusal> {
        let accounts = self.directory.accounts().await?;
        is_admin(&accounts, &actor.number)
            .then_some(accounts)
            .ok_or(Refusal::Forbidden)
    }

    async fn listed(&self, accounts: &[Account]) -> Result<Vec<Listed>, Refusal> {
        let last = last_admin(accounts);
        let mut everybody = Vec::with_capacity(accounts.len());
        for account in accounts {
            everybody.push(Listed {
                user_id: account.user_id.clone(),
                name: self.directory.called(&account.user_id).await?,
                email: account.email.clone(),
                state: account.state(),
                roles: account.rights().roles,
                revision: account.revision(),
                last_admin: last == Some(account.user_id.as_str()),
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
    pub async fn password_changed_at(
        &self,
        user_id: &str,
    ) -> Result<Option<DateTime<Utc>>, Refusal> {
        self.directory
            .password_changed_at(user_id)
            .await?
            .ok_or(Refusal::NotFound)
    }

    /// The names of `ids`, for anybody of the staff.
    pub async fn names(&self, ids: &[String]) -> Result<Vec<(String, String)>, Refusal> {
        Ok(self.directory.names(ids).await?)
    }

    /// Makes a change to its end, though the caller hangs up: half a change is worse than an unread answer.
    pub async fn change(
        self: &Arc<Self>,
        actor: Actor,
        change: Change,
        reason: String,
    ) -> Result<Done, Refusal> {
        let accounts = Arc::clone(self);
        tokio::spawn(staff_address::carried(async move {
            accounts.make(actor, change, reason).await
        }))
        .await
        .map_err(|error| Refusal::Unavailable(error.to_string()))?
    }

    async fn make(&self, actor: Actor, change: Change, reason: String) -> Result<Done, Refusal> {
        let reason = one_line(&reason, 300)?;
        // Asked before the wait too: nobody else makes an administrator wait.
        self.accounts_for(&actor).await?;
        let _alone = self.ledger.alone().await?;
        // One whose right was taken before the database was put back gives nobody any.
        self.take_again_if_put_back(self.ledger.last_look().await?)
            .await?;
        let accounts = self.accounts_for(&actor).await?;
        // What was done past the console is told now: after this change the record would say the same as Zitadel.
        self.compare(&accounts).await?;
        match change {
            Change::Invite { email, name, roles } => {
                let roles = known(roles)?;
                self.invite(&accounts, actor, reason, (&email, &name), roles)
                    .await
            }
            Change::Roles {
                user_id,
                roles,
                revision,
            } => {
                let account = found(&accounts, &user_id)?;
                let roles = known(roles)?;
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
                self.set_roles(account, Some(actor), reason, roles).await
            }
            Change::Name { user_id, name } => {
                let account = found(&accounts, &user_id)?;
                self.rename(account, actor, reason, one_line(&name, 100)?)
                    .await
            }
            Change::Deactivate { user_id } => {
                let account = found(&accounts, &user_id)?;
                if last_admin(&accounts) == Some(user_id.as_str()) {
                    return Err(Refusal::LastAdmin);
                }
                self.deactivate(account, Some(actor), reason).await
            }
            Change::PasswordLink { user_id } => {
                let account = found(&accounts, &user_id)?;
                if account.state() != StaffState::Active {
                    return Err(Refusal::NotActive);
                }
                self.link_to_a_new_password(account, actor, reason).await
            }
        }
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
        let entry = Entry {
            before: there.map(|there| json!(there.rights())),
            ..entry(
                Some(actor),
                "staff.invite",
                "create",
                &account,
                &asked,
                reason,
            )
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
        actor: Option<Actor>,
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

    /// Gives the person a name, the first or another: what their tokens and the console call them from then on. The record
    /// says that it changed, not what to.
    async fn rename(
        &self,
        account: &Account,
        actor: Actor,
        reason: String,
        name: String,
    ) -> Result<Done, Refusal> {
        let rights = account.rights();
        let entry = entry(
            Some(actor),
            "staff.name",
            "modify",
            account,
            &rights,
            reason,
        );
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

    /// Shuts every door at once: both grants, then the account.
    async fn deactivate(
        &self,
        account: &Account,
        actor: Option<Actor>,
        reason: String,
    ) -> Result<Done, Refusal> {
        let asked = Rights {
            console: false,
            roles: Vec::new(),
        };
        let entry = entry(actor, "staff.deactivate", "remove", account, &asked, reason);
        self.recorded(&entry, async {
            self.directory.shut_console(account).await?;
            self.directory.give(account, &[]).await?;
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
                Some(actor),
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
    actor: Option<Actor>,
    action: &'static str,
    operation: &'static str,
    account: &Account,
    asked: &Rights,
    reason: String,
) -> Entry {
    Entry {
        change_id: AuditChangeId::now_v7(),
        actor,
        action,
        operation,
        account: account.user_id.clone(),
        before: Some(json!(account.rights())),
        after: Some(json!(asked)),
        reason,
    }
}

/// `roles` in one order and once each, when every one is a role there is.
fn known(mut roles: Vec<String>) -> Result<Vec<String>, Refusal> {
    roles.sort();
    roles.dedup();
    let known = |role: &String| roles::ALL.iter().any(|one| one.key == role);
    roles
        .iter()
        .all(known)
        .then_some(roles)
        .ok_or(Refusal::Invalid)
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
    use std::time::Duration;

    use serde_json::json;
    use sqlx::postgres::PgPoolOptions;
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};

    use super::{
        address, new_number, one_line, Actor, Refusal, StaffAccounts, StaffAccountsSettings,
    };

    const KEY: &str = "synthetic-key-nobody-may-read";

    #[expect(clippy::disallowed_methods, reason = "a record nobody answers for")]
    fn made(zitadel: &str, directory: String) -> anyhow::Result<StaffAccounts> {
        let settings = StaffAccountsSettings {
            zitadel: zitadel.to_owned(),
            directory,
        };
        let pool = PgPoolOptions::new()
            .acquire_timeout(Duration::from_millis(200))
            .connect_lazy("postgres://nobody@127.0.0.1:1/synthetic")?;
        StaffAccounts::new(&settings, "https://identity.example.test", "5", pool)
    }

    impl StaffAccounts {
        /// Staff accounts over the Zitadel at `zitadel`, with a record nobody answers for.
        pub fn for_test(zitadel: &str) -> anyhow::Result<Self> {
            let directory = json!({
                "token": KEY, "user": "1", "organization": "2", "access_project": "3",
                "access_role": "staff", "login_pages": "4",
            });
            made(zitadel, directory.to_string())
        }
    }

    /// The key opens every staff account, so nothing that is logged or answered may hold it.
    #[tokio::test]
    async fn no_refusal_says_the_key() -> anyhow::Result<()> {
        // A key of the wrong shape, which a reader's own error would quote.
        let unread = [json!(KEY), json!({"token": {"was": KEY}}), json!([KEY])]
            .map(|directory| made("http://127.0.0.1:1", directory.to_string()));
        for refused in unread {
            let Err(error) = refused else {
                anyhow::bail!("a key that does not read was taken");
            };
            assert!(!format!("{error:?}").contains(KEY));
        }
        // A login server that says back what it was asked with, and one that is not there.
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(403).set_body_json(
                json!({"code": "permission_denied", "message": format!("Bearer {KEY}")}),
            ))
            .mount(&server)
            .await;
        let actor = Actor {
            number: "9".to_owned(),
            request: None,
        };
        for url in [server.uri(), "http://127.0.0.1:1".to_owned()] {
            let Err(refusal) = StaffAccounts::for_test(&url)?.list(&actor).await else {
                anyhow::bail!("a list nobody answered");
            };
            assert!(matches!(refusal, Refusal::Unavailable(_)));
            assert!(!format!("{refusal:?}").contains(KEY));
        }
        let asked = server.received_requests().await.unwrap_or_default();
        assert!(!asked.is_empty(), "the login server was asked with the key");
        Ok(())
    }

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
