//! Synthetic members: the load members, the owner's temporary members and the one that checks a deployment.
//!
//! `infra/identity-zitadel` makes their sign-ins (`aws-platform.contract.json` `identity.synthetic_members`) and names
//! each, with its kind, in the member link secret. The service makes a member of such a sign-in at its first look,
//! marked in `member.synthetic_member` in the same transaction. The mark alone stands in for an identity verification
//! (in a claim, the temporary member's alone: `identity::name_is`; the `check` one's for none, `member.signed_in`), and keeps the member out of the third-party recipients and the notifications.
//! What one temporary member keeps private opens to the other by its address (`member.shown_listing`).
use std::collections::HashMap;

use anyhow::{ensure, Context};

use crate::me::{self, Known};
use crate::{AppState, MemberKind, NewMember, Proof};

/// The kinds a synthetic member may be of.
const KINDS: [&str; 3] = ["load", "temporary", "check"];

/// The synthetic sign-ins the settings name, subject to kind ([`KINDS`]); none is no synthetic member.
///
/// # Errors
/// The value is not a JSON object of subjects and those kinds.
pub fn kinds(value: Option<&str>) -> anyhow::Result<HashMap<String, String>> {
    let Some(value) = value else {
        return Ok(HashMap::new());
    };
    let kinds: HashMap<String, String> = serde_json::from_str(value)
        .context("the synthetic members are a JSON object of subjects and kinds")?;
    ensure!(
        kinds.values().all(|kind| KINDS.contains(&kind.as_str())),
        "a synthetic member's kind is one of {KINDS:?}"
    );
    Ok(kinds)
}

/// Who signs in as `subject`, as [`me::known`] answers; a synthetic sign-in with no member yet is made one first, with
/// no contact.
///
/// # Errors
/// The store or the audit event fails.
pub async fn known(state: &AppState, subject: &str) -> anyhow::Result<Option<Known>> {
    let found = me::known(&state.pool, subject).await?;
    let (None, Some(kind)) = (&found, state.synthetic.get(subject)) else {
        return Ok(found);
    };
    let new = NewMember {
        kind: MemberKind::Person,
        identity_token: String::new(),
        consents: Vec::new(),
    };
    state
        .queries
        .sign_up(
            &state.pool,
            state.vault.as_ref(),
            subject,
            &new,
            Proof::Synthetic(kind),
        )
        .await
        .map_err(|error| anyhow::anyhow!("a synthetic member's sign-up: {error}"))?;
    Ok(me::known(&state.pool, subject).await?)
}

#[cfg(test)]
mod tests {
    use super::kinds;

    #[test]
    fn a_kind_is_a_known_one() -> anyhow::Result<()> {
        assert!(kinds(None)?.is_empty());
        assert_eq!(
            kinds(Some(r#"{"1":"load","2":"temporary","3":"check"}"#))?.len(),
            3
        );
        assert!(kinds(Some(r#"{"1":"staff"}"#)).is_err());
        assert!(kinds(Some("[]")).is_err());
        Ok(())
    }
}
