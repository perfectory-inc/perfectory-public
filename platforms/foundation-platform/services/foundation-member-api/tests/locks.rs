//! A locked account opens again for the person who set a new password with the code from their mail, and for no one
//! else's change of it.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use anyhow::bail;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use foundation_member_api::locks::{look, Accounts, Event, Read};

const LOGIN_PAGE: &str = "900000000000000001";
const MEMBERS_PAGE: &str = "900000000000000003";
const ADMINISTRATOR: &str = "900000000000000002";
const LOCK: &str = "user.locked";
const UNLOCK: &str = "user.unlocked";
const CHANGE: &str = "user.human.password.changed";
const WRONG_CODE: &str = "user.human.mfa.otp.check.failed";

/// Accounts with their events, oldest first; `silent` fails to answer the first time it is asked for by itself.
struct Fake {
    accounts: Vec<(&'static str, Vec<(&'static str, &'static str)>)>,
    asked: Mutex<Vec<String>>,
    unlocked: Mutex<Vec<String>>,
}

fn told(user: &str, events: &[(&'static str, &'static str)]) -> Vec<Event> {
    let one = |(sequence, (kind, by)): (usize, &(&str, &str))| Event {
        user: user.to_owned(),
        sequence: sequence.to_string(),
        kind: (*kind).to_owned(),
        by: (*by).to_owned(),
        at: Utc::now(),
    };
    events.iter().enumerate().map(one).collect()
}

fn note(kept: &Mutex<Vec<String>>, user: &str) -> usize {
    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
    kept.push(user.to_owned());
    kept.iter().filter(|one| *one == user).count()
}

#[async_trait]
impl Accounts for Fake {
    async fn since(&self, _: DateTime<Utc>) -> anyhow::Result<Vec<Event>> {
        let every = self
            .accounts
            .iter()
            .flat_map(|(user, events)| told(user, events));
        Ok(every
            .filter(|event| [LOCK, CHANGE].contains(&event.kind.as_str()))
            .collect())
    }
    async fn of(&self, user: &str) -> anyhow::Result<Vec<Event>> {
        if note(&self.asked, user) == 1 && user == "silent" {
            bail!("synthetic: Zitadel does not answer");
        }
        let events = self.accounts.iter().find(|(id, _)| *id == user);
        let mut events = events.map_or_else(Vec::new, |(_, events)| told(user, events));
        events.reverse();
        Ok(events)
    }
    async fn guessed_at(&self, user: &str) -> anyhow::Result<bool> {
        let events = self.accounts.iter().find(|(id, _)| *id == user);
        Ok(events.is_some_and(|(_, events)| events.iter().any(|(kind, _)| *kind == WRONG_CODE)))
    }
    async fn login_clients(&self) -> anyhow::Result<BTreeSet<String>> {
        Ok([LOGIN_PAGE, MEMBERS_PAGE].map(str::to_owned).into())
    }
    async fn unlock(&self, user: &str) -> anyhow::Result<()> {
        note(&self.unlocked, user);
        Ok(())
    }
}

#[tokio::test]
async fn only_the_mailed_code_opens_a_locked_account() -> anyhow::Result<()> {
    let (lock, change) = ((LOCK, LOGIN_PAGE), (CHANGE, LOGIN_PAGE));
    let accounts = Fake {
        accounts: vec![
            ("still-locked", vec![lock]),
            ("silent", vec![lock, change]),
            ("proved", vec![lock, change]),
            // Wrong codes of the second factor too, however few: the mailbox is not enough.
            ("wrong-codes", vec![(WRONG_CODE, LOGIN_PAGE), lock, change]),
            // Someone locked them on the members' page; they proved themselves on the staff's.
            ("locked-elsewhere", vec![(LOCK, MEMBERS_PAGE), change]),
            ("never-locked", vec![change]),
            ("by-an-administrator", vec![lock, (CHANGE, ADMINISTRATOR)]),
            // Proved once, and locked again since.
            ("locked-again", vec![lock, change, lock]),
            // Opened already: a later change of the password is no unlock.
            ("opened", vec![lock, (UNLOCK, ADMINISTRATOR), change]),
            // An administrator locked it: the person's own change does not undo that.
            ("shut-out", vec![(LOCK, ADMINISTRATOR), change]),
        ],
        asked: Mutex::default(),
        unlocked: Mutex::default(),
    };
    let mut read = Read::default();
    assert!(
        look(&accounts, &mut read).await.is_err(),
        "silence is told of"
    );
    let unlocked = || {
        let kept = accounts.unlocked.lock();
        kept.unwrap_or_else(PoisonError::into_inner).clone()
    };
    assert_eq!(
        unlocked(),
        ["proved", "locked-elsewhere"],
        "and the others were still looked at"
    );
    // The next look tries the silent one again and no other, and finds no new lock.
    assert!(!look(&accounts, &mut read).await?);
    assert_eq!(unlocked(), ["proved", "locked-elsewhere", "silent"]);
    assert!(!look(&accounts, &mut read).await?);
    assert_eq!(unlocked(), ["proved", "locked-elsewhere", "silent"]);
    Ok(())
}
