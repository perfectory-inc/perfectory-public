//! A staff account as the console shows it, and what may be done to it. No I/O.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// The role whose holder changes staff accounts.
pub const ADMIN: &str = "Admin";

/// One project's grant to one person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub id: String,
    pub active: bool,
    pub roles: Vec<String>,
}

/// One person of the staff organization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub user_id: String,
    pub name: String,
    pub email: String,
    /// The account is not switched off.
    pub enabled: bool,
    /// The person has set a password, or another way in.
    pub can_sign_in: bool,
    pub access: Option<Grant>,
    pub platform: Option<Grant>,
}

/// Where a person stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StaffState {
    /// Signs in and works.
    Active,
    /// Was given a link and has set no password yet.
    Invited,
    /// Let out, or never fully let in.
    Inactive,
}

/// What a person holds, as the record keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rights {
    pub console: bool,
    pub roles: Vec<String>,
}

impl Account {
    pub fn rights(&self) -> Rights {
        let on = |grant: &Option<Grant>| grant.as_ref().filter(|grant| grant.active).cloned();
        Rights {
            console: self.enabled && on(&self.access).is_some(),
            roles: on(&self.platform)
                .map(|grant| grant.roles)
                .unwrap_or_default(),
        }
    }

    pub fn state(&self) -> StaffState {
        match (self.rights().console, self.can_sign_in) {
            (true, true) => StaffState::Active,
            (true, false) => StaffState::Invited,
            (false, _) => StaffState::Inactive,
        }
    }

    /// What a change was decided on: another value and somebody changed the rights since.
    pub fn revision(&self) -> String {
        let rights = self.rights();
        let console = if rights.console { "on" } else { "off" };
        format!("{console}:{}", rights.roles.join(","))
    }

    fn holds(&self, role: &str) -> bool {
        self.state() == StaffState::Active && self.rights().roles.iter().any(|held| held == role)
    }
}

/// The account that asks, when it may change staff accounts now: Zitadel's word, not its token's.
pub fn is_admin(accounts: &[Account], subject: &str) -> bool {
    accounts
        .iter()
        .any(|account| account.user_id == subject && account.holds(ADMIN))
}

/// The one working administrator, when there is but one.
pub fn last_admin(accounts: &[Account]) -> Option<&str> {
    only(accounts.iter().filter(|account| account.holds(ADMIN)))
}

/// The one working holder of the data roles' administrator, when there is but one.
pub fn last_master<'a>(accounts: &'a [Account], masters: &BTreeSet<String>) -> Option<&'a str> {
    only(accounts.iter().filter(|account| {
        account.state() == StaffState::Active && masters.contains(&account.user_id)
    }))
}

fn only<'a>(mut holders: impl Iterator<Item = &'a Account>) -> Option<&'a str> {
    let first = holders.next()?;
    holders.next().is_none().then_some(first.user_id.as_str())
}

#[cfg(test)]
pub mod tests {
    use std::collections::BTreeSet;

    use super::{is_admin, last_admin, last_master, Account, Grant, StaffState};

    pub fn person(user_id: &str, roles: &[&str]) -> Account {
        let grant = |roles: &[&str]| Grant {
            id: format!("g{user_id}"),
            active: true,
            roles: roles.iter().map(ToString::to_string).collect(),
        };
        Account {
            user_id: user_id.to_owned(),
            name: "합성 직원".to_owned(),
            email: format!("{user_id}@example.invalid"),
            enabled: true,
            can_sign_in: true,
            access: Some(grant(&["staff"])),
            platform: (!roles.is_empty()).then(|| grant(roles)),
        }
    }

    #[test]
    fn a_state_is_the_console_grant_the_account_and_the_password_together() {
        let working = person("1", &["Admin"]);
        assert_eq!(working.state(), StaffState::Active);
        assert_eq!(working.revision(), "on:Admin");
        let invited = Account {
            can_sign_in: false,
            ..working.clone()
        };
        assert_eq!(invited.state(), StaffState::Invited);
        let switched_off = Account {
            enabled: false,
            ..working.clone()
        };
        assert_eq!(switched_off.state(), StaffState::Inactive);
        let half_made = Account {
            access: None,
            ..working.clone()
        };
        assert_eq!(half_made.state(), StaffState::Inactive);
        let mut roles_off = working;
        if let Some(grant) = roles_off.platform.as_mut() {
            grant.active = false;
        }
        assert_eq!(roles_off.rights().roles, Vec::<String>::new());
        assert_eq!(roles_off.revision(), "on:");
    }

    #[test]
    fn only_a_working_administrator_counts_as_one() {
        let admin = person("1", &["Admin"]);
        let invited = Account {
            can_sign_in: false,
            ..person("2", &["Admin"])
        };
        let let_out = Account {
            enabled: false,
            ..person("3", &["Admin"])
        };
        let all = [admin, invited, let_out, person("4", &["Operator"])];
        assert_eq!(last_admin(&all), Some("1"));
        assert!(is_admin(&all, "1"));
        for other in ["2", "3", "4", "5"] {
            assert!(!is_admin(&all, other));
        }
        assert_eq!(
            last_admin(&[person("1", &["Admin"]), person("2", &["Admin"])]),
            None
        );
        assert_eq!(last_admin(&[]), None);
    }

    #[test]
    fn the_last_holder_of_the_data_roles_is_counted_among_those_who_work() {
        let masters = BTreeSet::from(["1".to_owned(), "2".to_owned()]);
        let working = person("1", &[]);
        let let_out = Account {
            enabled: false,
            ..person("2", &[])
        };
        assert_eq!(
            last_master(&[working.clone(), let_out], &masters),
            Some("1")
        );
        assert_eq!(last_master(&[working, person("2", &[])], &masters), None);
    }
}
