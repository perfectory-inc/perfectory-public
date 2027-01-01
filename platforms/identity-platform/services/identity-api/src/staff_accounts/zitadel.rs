//! Zitadel as the staff organization's one key reaches it: the only file that calls it for staff accounts.
//!
//! The key holds `ORG_USER_MANAGER` of the staff organization alone. That role may set anybody's password there, so no
//! call here does (a test reads this file for it), and [`super::daily`] looks every day for one that did.
//! Zitadel answers by the instance its `Host` names, and as if over HTTPS: TLS ends at Cloudflare.

use std::collections::HashMap;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::{DateTime, Utc};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};

use super::account::{Account, Grant};

const USERS: &str = "zitadel.user.v2.UserService";
const GRANTS: &str = "zitadel.authorization.v2.AuthorizationService";
/// The most one answer lists (Zitadel's own ceiling): a longer list is a failure, never a cut one.
const PAGE: u64 = 1000;
/// Where an administrator's name for the person is kept. The profile's own is the person's to change; this one tokens
/// carry (`infra/zitadel/actions/principal-kind.js`) and the console shows.
const NAME: &str = "staff_name";
/// How often, and how far apart, a change is looked for in what Zitadel lists, which follows what it was told.
const LOOKS: (usize, Duration) = (20, Duration::from_millis(250));

/// What the identity configuration writes for this program alone (`infra/identity-zitadel` output `staff_rights`).
#[derive(Clone, Deserialize)]
pub struct StaffDirectorySettings {
    /// The machine user's token.
    pub(crate) token: String,
    /// The machine user itself, as a history names who did something.
    pub(crate) user: String,
    /// The staff organization.
    pub(crate) organization: String,
    /// The project whose one role opens the console, and that role.
    pub(crate) access_project: String,
    pub(crate) access_role: String,
    /// The login pages' machine user: who sets a password a person chose with a link or an e-mail.
    pub(crate) login_pages: String,
}

/// A call Zitadel refused or never answered: what was asked and its code, never what it said of a person.
#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error("{method}: {source}")]
    Unreachable {
        method: &'static str,
        source: reqwest::Error,
    },
    #[error("{method}: {status} {code}")]
    Refused {
        method: &'static str,
        status: u16,
        code: String,
    },
    #[error("{0}")]
    Unexpected(&'static str),
}

/// One line of a user's history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub at: DateTime<Utc>,
    pub kind: String,
    pub by: String,
}

/// The staff organization's accounts and grants.
pub struct Directory {
    client: reqwest::Client,
    url: String,
    issuer: Url,
    issuer_host: String,
    platform_project: String,
    pub(super) settings: StaffDirectorySettings,
}

impl Directory {
    /// The directory at `url`, whose instance is the one `issuer` names; `platform_project` holds the staff's roles.
    ///
    /// # Errors
    /// The issuer names no host, or the HTTP client cannot be built.
    pub fn new(
        url: &str,
        issuer: &str,
        platform_project: &str,
        settings: StaffDirectorySettings,
    ) -> anyhow::Result<Self> {
        let issuer = Url::parse(issuer)?;
        let host = issuer
            .host_str()
            .ok_or_else(|| anyhow::anyhow!("the issuer names no host"))?;
        let issuer_host = issuer
            .port()
            .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"));
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                // A Zitadel that stops ends the connections kept to it unannounced, under a request that is on its way.
                .pool_max_idle_per_host(0)
                .build()?,
            url: url.trim_end_matches('/').to_owned(),
            issuer,
            issuer_host,
            platform_project: platform_project.to_owned(),
            settings,
        })
    }

    async fn post(&self, method: &'static str, path: &str, body: &Value) -> Result<Value, Failure> {
        let unreachable = |source: reqwest::Error| Failure::Unreachable {
            method,
            source: source.without_url(),
        };
        let response = self
            .client
            .post(format!("{}/{path}", self.url))
            .bearer_auth(&self.settings.token)
            .header("Host", &self.issuer_host)
            .header("X-Forwarded-Proto", "https")
            .header("x-zitadel-orgid", &self.settings.organization)
            .json(body)
            .send()
            .await
            .map_err(unreachable)?;
        let status = response.status();
        if status.is_success() {
            return response.json().await.map_err(unreachable);
        }
        let answer: Value = response.json().await.unwrap_or_default();
        Err(Failure::Refused {
            method,
            status: status.as_u16(),
            code: answer["code"].as_str().unwrap_or("unknown").to_owned(),
        })
    }

    async fn users(&self, method: &'static str, body: &Value) -> Result<Value, Failure> {
        self.post(method, &format!("{USERS}/{method}"), body).await
    }

    async fn grants(&self, method: &'static str, body: &Value) -> Result<Value, Failure> {
        self.post(method, &format!("{GRANTS}/{method}"), body).await
    }

    /// The people of the staff organization, or those of `ids` alone. A machine user is none.
    async fn people(&self, ids: Option<&[String]>) -> Result<Vec<Value>, Failure> {
        let mut who = vec![
            json!({"organizationIdQuery": {"organizationId": self.settings.organization}}),
            json!({"typeQuery": {"type": "TYPE_HUMAN"}}),
        ];
        who.extend(ids.map(|ids| json!({"inUserIdsQuery": {"userIds": ids}})));
        let body = json!({"query": {"limit": PAGE}, "queries": who});
        let answer = self.users("ListUsers", &body).await?;
        whole(&answer, "result", &answer["details"]["totalResult"])
    }

    /// Every person of the staff organization with what they were given.
    pub async fn accounts(&self) -> Result<Vec<Account>, Failure> {
        let given = json!({"pagination": {"limit": PAGE}, "filters": [
            {"userOrganizationId": {"id": self.settings.organization}},
        ]});
        let (people, grants) =
            tokio::try_join!(self.people(None), self.grants("ListAuthorizations", &given))?;
        let grants = whole(
            &grants,
            "authorizations",
            &grants["pagination"]["totalResult"],
        )?;
        let mut held = self.held(&grants)?;
        let mut accounts = Vec::with_capacity(people.len());
        for person in &people {
            let mut account =
                account(person).ok_or(Failure::Unexpected("a user without an id or an address"))?;
            account.access = held.remove(&(account.user_id.clone(), true));
            account.platform = held.remove(&(account.user_id.clone(), false));
            if !account.can_sign_in {
                account.can_sign_in = self.can_sign_in(&account.user_id).await?;
            }
            accounts.push(account);
        }
        Ok(accounts)
    }

    /// Each person's grant of the two projects, by the person and whether it is the console's.
    fn held(&self, grants: &[Value]) -> Result<HashMap<(String, bool), Grant>, Failure> {
        let mut held = HashMap::new();
        for grant in grants {
            let project = grant["project"]["id"].as_str().unwrap_or_default();
            let console = project == self.settings.access_project;
            if !console && project != self.platform_project {
                continue;
            }
            let (Some(id), Some(user)) = (grant["id"].as_str(), grant["user"]["id"].as_str())
            else {
                return Err(Failure::Unexpected("a grant without an id or a user"));
            };
            let mut roles: Vec<String> = grant["roles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|role| role["key"].as_str().map(str::to_owned))
                .collect();
            roles.sort();
            let one = Grant {
                id: id.to_owned(),
                active: grant["state"] == "STATE_ACTIVE",
                roles,
            };
            if held.insert((user.to_owned(), console), one).is_some() {
                return Err(Failure::Unexpected(
                    "two grants of one project to one person",
                ));
            }
        }
        Ok(held)
    }

    /// Waits until Zitadel lists the account as `done` wants it, and answers everybody as they are then.
    pub async fn seen(
        &self,
        user_id: &str,
        done: impl Fn(&Account) -> bool + Send + Sync,
    ) -> Result<Vec<Account>, Failure> {
        for _ in 0..LOOKS.0 {
            let accounts = self.accounts().await?;
            let mine = |account: &&Account| account.user_id == user_id;
            if accounts.iter().find(mine).is_some_and(&done) {
                return Ok(accounts);
            }
            tokio::time::sleep(LOOKS.1).await;
        }
        Err(Failure::Unexpected(
            "a change Zitadel took is not in what it lists",
        ))
    }

    /// Whether a person whose password was never changed has another way in, or one set as the account was made.
    async fn can_sign_in(&self, user_id: &str) -> Result<bool, Failure> {
        let ways = self
            .users("ListAuthenticationMethodTypes", &json!({"userId": user_id}))
            .await?;
        Ok(ways["authMethodTypes"]
            .as_array()
            .is_some_and(|ways| !ways.is_empty()))
    }

    /// Makes the person's account, which opens nothing until it holds a grant and has a password.
    pub async fn create(&self, user_id: &str, email: &str, name: &str) -> Result<(), Failure> {
        // Zitadel wants a profile's names; its login pages alone show them, to the person.
        let body = json!({
            "organizationId": self.settings.organization,
            "userId": user_id,
            "username": email,
            "human": {
                "profile": {"givenName": name, "familyName": name, "displayName": name},
                "email": {"email": email, "isVerified": true},
            },
        });
        self.users("CreateUser", &body).await.map(drop)
    }

    /// Writes the name an administrator gives the person, and waits until Zitadel answers it.
    pub async fn call(&self, user_id: &str, name: &str) -> Result<(), Failure> {
        let entry = json!({"key": NAME, "value": STANDARD.encode(name)});
        let body = json!({"userId": user_id, "metadata": [entry]});
        self.users("SetUserMetadata", &body).await?;
        for _ in 0..LOOKS.0 {
            if self.called(user_id).await?.as_deref() == Some(name) {
                return Ok(());
            }
            tokio::time::sleep(LOOKS.1).await;
        }
        Err(Failure::Unexpected(
            "a name Zitadel took is not what it answers",
        ))
    }

    /// The name an administrator gave the person, when one did.
    pub async fn called(&self, user_id: &str) -> Result<Option<String>, Failure> {
        let body = json!({"userId": user_id, "filters": [{"keyFilter": {"key": NAME}}]});
        let answer = self.users("ListUserMetadata", &body).await?;
        let Some(value) = answer["metadata"][0]["value"].as_str() else {
            return Ok(None);
        };
        let name = STANDARD.decode(value).ok();
        name.and_then(|name| String::from_utf8(name).ok())
            .map(Some)
            .ok_or(Failure::Unexpected("a name that is no text"))
    }

    /// Lets the person into the console.
    pub async fn open_console(&self, account: &Account) -> Result<(), Failure> {
        let role = [self.settings.access_role.clone()];
        let project = &self.settings.access_project;
        self.hold(&account.user_id, project, account.access.as_ref(), &role)
            .await
    }

    /// Shuts the console to the person.
    pub async fn shut_console(&self, account: &Account) -> Result<(), Failure> {
        let project = &self.settings.access_project;
        self.hold(&account.user_id, project, account.access.as_ref(), &[])
            .await
    }

    /// Gives the person exactly `roles`.
    pub async fn give(&self, account: &Account, roles: &[String]) -> Result<(), Failure> {
        let held = account.platform.as_ref();
        self.hold(&account.user_id, &self.platform_project, held, roles)
            .await
    }

    /// One person's grant of one project becomes `roles`. None is a grant switched off, not deleted: its history stays.
    async fn hold(
        &self,
        user_id: &str,
        project: &str,
        held: Option<&Grant>,
        roles: &[String],
    ) -> Result<(), Failure> {
        let Some(grant) = held else {
            if roles.is_empty() {
                return Ok(());
            }
            let body = json!({
                "userId": user_id,
                "projectId": project,
                "organizationId": self.settings.organization,
                "roleKeys": roles,
            });
            return self.grants("CreateAuthorization", &body).await.map(drop);
        };
        let id = json!({"id": grant.id});
        if roles.is_empty() {
            if grant.active {
                self.grants("DeactivateAuthorization", &id).await?;
            }
            return Ok(());
        }
        if grant.roles != roles {
            let body = json!({"id": grant.id, "roleKeys": roles});
            self.grants("UpdateAuthorization", &body).await?;
        }
        if !grant.active {
            self.grants("ActivateAuthorization", &id).await?;
        }
        Ok(())
    }

    /// Switches the account on or off. Off, no sign-in and no refresh of a token it holds.
    pub async fn enable(&self, account: &Account, on: bool) -> Result<(), Failure> {
        if account.enabled == on {
            return Ok(());
        }
        let method = if on {
            "ReactivateUser"
        } else {
            "DeactivateUser"
        };
        self.users(method, &json!({"userId": account.user_id}))
            .await
            .map(drop)
    }

    /// The link a new staff member sets their password with. A new one ends the last.
    pub async fn invite_link(&self, user_id: &str) -> Result<String, Failure> {
        let body = json!({"userId": user_id, "returnCode": {}});
        let answer = self.users("CreateInviteCode", &body).await?;
        self.link(
            "verify",
            user_id,
            &answer["inviteCode"],
            &[("invite", "true")],
        )
    }

    /// The link a staff member sets a new password with. A new one ends the last.
    pub async fn password_link(&self, user_id: &str) -> Result<String, Failure> {
        let body = json!({"userId": user_id, "returnCode": {}});
        let answer = self.users("PasswordReset", &body).await?;
        self.link("password/set", user_id, &answer["verificationCode"], &[])
    }

    /// A page of Login V2 with its code, as its own mails link it (`infra/identity-edge/login-links.mjs`).
    fn link(
        &self,
        page: &str,
        user_id: &str,
        code: &Value,
        more: &[(&str, &str)],
    ) -> Result<String, Failure> {
        let code = code
            .as_str()
            .ok_or(Failure::Unexpected("a link was asked for and no code came"))?;
        let mut link = self.issuer.clone();
        link.set_path(&format!("/ui/v2/login/{page}"));
        link.query_pairs_mut()
            .extend_pairs(more)
            .append_pair("userId", user_id)
            .append_pair("code", code)
            .append_pair("organization", &self.settings.organization);
        Ok(link.into())
    }

    /// The names of `ids`, without a number that is nobody of the staff organization's people or that nobody named.
    pub async fn names(&self, ids: &[String]) -> Result<Vec<(String, String)>, Failure> {
        let mut names = Vec::new();
        for person in self.people(Some(ids)).await?.iter().filter_map(account) {
            if let Some(name) = self.called(&person.user_id).await? {
                names.push((person.user_id, name));
            }
        }
        Ok(names)
    }

    /// When the person's password was last set: none in it when it never was, and none at all when they are nobody of the
    /// staff organization's people.
    pub async fn password_changed_at(
        &self,
        user_id: &str,
    ) -> Result<Option<Option<DateTime<Utc>>>, Failure> {
        let people = self.people(Some(&[user_id.to_owned()])).await?;
        let person = people.iter().find(|person| person["userId"] == user_id);
        let Some(person) = person else {
            return Ok(None);
        };
        let Some(at) = person["human"]["passwordChanged"].as_str() else {
            return Ok(Some(None));
        };
        at.parse()
            .map(|at| Some(Some(at)))
            .map_err(|_| Failure::Unexpected("a password without a time"))
    }

    /// What was done to the account and by whom, newest first and at least back to `since`. It carries no password, and no hash of one.
    pub async fn history(
        &self,
        user_id: &str,
        since: DateTime<Utc>,
    ) -> Result<Vec<Event>, Failure> {
        let path = format!("management/v1/users/{user_id}/changes/_search");
        let body = json!({"query": {"limit": PAGE}});
        let answer = self.post("ListUserChanges", &path, &body).await?;
        let lines = answer["result"].as_array().map_or(&[][..], Vec::as_slice);
        let events = lines
            .iter()
            .map(|line| {
                Some(Event {
                    at: line["changeDate"].as_str()?.parse().ok()?,
                    kind: line["eventType"]["key"].as_str()?.to_owned(),
                    by: line["editorId"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(Failure::Unexpected(
                "a line of a history without a time or a kind",
            ))?;
        if events.len() as u64 >= PAGE && events.iter().all(|event| event.at >= since) {
            return Err(Failure::Unexpected("a history longer than one answer"));
        }
        Ok(events)
    }
}

/// The list under `key`, when the answer holds all of it.
fn whole(answer: &Value, key: &str, total: &Value) -> Result<Vec<Value>, Failure> {
    let listed = answer[key].as_array().cloned().unwrap_or_default();
    let total = total
        .as_str()
        .map_or(Some(0), |total| total.parse::<usize>().ok());
    if total == Some(listed.len()) {
        Ok(listed)
    } else {
        Err(Failure::Unexpected("a list Zitadel did not answer whole"))
    }
}

/// A person as `ListUsers` answers one, before their grants.
fn account(person: &Value) -> Option<Account> {
    let human = person.get("human")?;
    let state = person["state"].as_str()?;
    Some(Account {
        user_id: person["userId"].as_str()?.to_owned(),
        email: human["email"]["email"].as_str()?.to_owned(),
        enabled: !matches!(state, "USER_STATE_INACTIVE" | "USER_STATE_DELETED"),
        can_sign_in: human["passwordChanged"].is_string(),
        access: None,
        platform: None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{account, whole, Directory, StaffDirectorySettings};

    fn directory() -> anyhow::Result<Directory> {
        let settings: StaffDirectorySettings = serde_json::from_value(json!({
            "token": "synthetic", "user": "1", "organization": "2", "access_project": "3",
            "access_role": "staff", "login_pages": "4",
        }))?;
        Directory::new(
            "http://identity.invalid:8080/",
            "https://id.example.test",
            "5",
            settings,
        )
    }

    /// The key may set anybody's password; this program never does.
    #[test]
    fn no_call_sets_a_password_and_no_other_file_calls_zitadel() {
        let mine = include_str!("zitadel.rs");
        let banned = ["Set", "Password"].concat();
        assert!(!mine.contains(&banned));
        assert!(!mine.contains(&["new", "Password"].concat()));
        assert!(!mine.contains(&["hashed", "Password"].concat()));
        for other in [
            include_str!("mod.rs"),
            include_str!("daily.rs"),
            include_str!("ledger.rs"),
            include_str!("account.rs"),
        ] {
            assert!(!other.contains("reqwest"));
        }
    }

    #[test]
    fn a_grant_of_another_project_is_no_right_and_a_second_of_one_project_is_refused(
    ) -> anyhow::Result<()> {
        let directory = directory()?;
        let grant = |id: &str, project: &str, state: &str| {
            json!({"id": id, "project": {"id": project}, "user": {"id": "9"}, "state": state,
                "roles": [{"key": "Operator"}, {"key": "Admin"}]})
        };
        let held = directory.held(&[
            grant("a", "3", "STATE_ACTIVE"),
            grant("b", "5", "STATE_INACTIVE"),
            grant("c", "77", "STATE_ACTIVE"),
        ])?;
        assert_eq!(held.len(), 2);
        let platform = &held[&("9".to_owned(), false)];
        assert!(!platform.active);
        assert_eq!(platform.roles, ["Admin", "Operator"]);
        assert!(directory
            .held(&[
                grant("a", "5", "STATE_ACTIVE"),
                grant("b", "5", "STATE_ACTIVE")
            ])
            .is_err());
        Ok(())
    }

    #[test]
    fn a_list_that_is_cut_is_a_failure() {
        let answer = json!({"result": [{}, {}]});
        assert!(whole(&answer, "result", &json!("2")).is_ok());
        assert!(whole(&answer, "result", &json!("3")).is_err());
        assert!(whole(&json!({}), "result", &json!(null)).is_ok());
    }

    #[test]
    fn a_link_opens_the_login_pages_own_page() -> anyhow::Result<()> {
        let directory = directory()?;
        assert_eq!(
            directory.link("password/set", "9", &json!("A1&B"), &[])?,
            "https://id.example.test/ui/v2/login/password/set?userId=9&code=A1%26B&organization=2"
        );
        assert_eq!(
            directory.link("verify", "9", &json!("A1"), &[("invite", "true")])?,
            "https://id.example.test/ui/v2/login/verify?invite=true&userId=9&code=A1&organization=2"
        );
        assert!(directory
            .link("verify", "9", &serde_json::Value::Null, &[])
            .is_err());
        Ok(())
    }

    #[test]
    fn a_machine_is_no_person_and_a_locked_person_is_still_one() {
        let person = |state: &str| json!({"userId": "9", "state": state, "human": {"email": {"email": "staff@example.invalid"}}});
        assert!(
            account(&json!({"userId": "8", "state": "USER_STATE_ACTIVE", "machine": {}})).is_none()
        );
        for (state, enabled) in [
            ("USER_STATE_ACTIVE", true),
            ("USER_STATE_LOCKED", true),
            ("USER_STATE_INACTIVE", false),
        ] {
            assert_eq!(
                account(&person(state)).map(|one| one.enabled),
                Some(enabled)
            );
        }
    }
}
