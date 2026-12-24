//! Synthetic members: the load members and the owner's temporary member.
//!
//! `infra/identity-zitadel` makes their sign-ins (`aws-platform.contract.json` `identity.synthetic_members`) and names
//! each, with its kind, in the member link secret. The service makes a member of such a sign-in at its first look,
//! marked in `member.synthetic_member` in the same transaction. The mark alone stands in for an identity verification
//! (in a claim, the temporary member's alone: `identity::name_is`), and keeps the member out of the third-party recipients and the notifications.
use std::collections::HashMap;

use anyhow::{ensure, Context};
use uuid::Uuid;

use crate::{AppState, MemberKind, NewContact, NewMember, Proof};

/// The synthetic sign-ins the settings name, subject to kind (`load` or `temporary`); none is no synthetic member.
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
        kinds
            .values()
            .all(|kind| kind == "load" || kind == "temporary"),
        "a synthetic member's kind is load or temporary"
    );
    Ok(kinds)
}

/// The member who signs in as `subject` and whether they count as verified, as `member_ref` answers; a synthetic
/// sign-in with no member yet is made one first, with no contact.
///
/// # Errors
/// The store or the audit event fails.
pub async fn member_ref(state: &AppState, subject: &str) -> anyhow::Result<Option<(Uuid, bool)>> {
    let found = state.queries.member_ref(&state.pool, subject).await?;
    let (None, Some(kind)) = (&found, state.synthetic.get(subject)) else {
        return Ok(found);
    };
    let new = NewMember {
        kind: MemberKind::Person,
        contact: NewContact {
            name: None,
            email: None,
            phone: None,
        },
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
            Some(Proof::Synthetic(kind)),
        )
        .await
        .map_err(|error| anyhow::anyhow!("a synthetic member's sign-up: {error}"))?;
    state.queries.member_ref(&state.pool, subject).await
}

#[cfg(test)]
mod tests {
    use super::kinds;

    #[test]
    fn the_kinds_are_load_or_temporary() -> anyhow::Result<()> {
        assert!(kinds(None)?.is_empty());
        assert_eq!(kinds(Some(r#"{"1":"load","2":"temporary"}"#))?.len(), 2);
        assert!(kinds(Some(r#"{"1":"staff"}"#)).is_err());
        assert!(kinds(Some("[]")).is_err());
        Ok(())
    }
}
