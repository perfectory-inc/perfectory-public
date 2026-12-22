//! Synthetic members: the load members, the owner's temporary member and the member flow probe's two.
//!
//! `infra/identity-zitadel` makes their sign-ins (`aws-platform.contract.json` `identity.synthetic_members`) and names
//! each, with its kind, in the member link secret. The service makes a member of such a sign-in at its first look,
//! marked in `member.synthetic_member` in the same transaction. The mark alone stands in for an identity verification,
//! and keeps the member out of the third-party recipients and, but for the probe's, the notifications: the probe reads
//! that its listing was approved. The load and temporary members go on launch day; the probe's stay.
use std::collections::HashMap;

use anyhow::{ensure, Context};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{business, AppState, MemberKind, NewContact, NewMember, Proof};

/// The kind of the member flow probe's members.
const PROBE: &str = "probe";

/// The probe members' one business: a number the tax office gives no one, so no member can claim it.
const PROBE_BUSINESS_NO: &str = "0000000000";

/// The synthetic sign-ins the settings name, subject to kind (`load`, `temporary` or `probe`); none is no synthetic member.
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
            .all(|kind| kind == "load" || kind == "temporary" || kind == PROBE),
        "a synthetic member's kind is load, temporary or probe"
    );
    Ok(kinds)
}

/// The member who signs in as `subject` (`MemberRef` of the contract).
///
/// A synthetic sign-in with no member yet is made one first, with no contact, and a probe's member is put in the probe
/// business, which it lists for.
///
/// # Errors
/// The store or the audit event fails.
pub async fn member_ref(state: &AppState, subject: &str) -> anyhow::Result<Option<Value>> {
    let kind = state.synthetic.get(subject);
    let found = match (state.queries.member_ref(&state.pool, subject).await?, kind) {
        (None, Some(kind)) => make(state, subject, kind).await?,
        (found, _) => found,
    };
    let Some((member_id, verified)) = found else {
        return Ok(None);
    };
    if kind.is_some_and(|kind| kind == PROBE) {
        join_probe_business(&state.pool, member_id).await?;
    }
    let probe = is_probe(&state.pool, member_id).await?;
    Ok(Some(
        json!({ "member_id": member_id, "identity_verified": verified, "probe": probe }),
    ))
}

/// Makes the member of the synthetic sign-in `subject`, marked as `kind`.
async fn make(state: &AppState, subject: &str, kind: &str) -> anyhow::Result<Option<(Uuid, bool)>> {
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

/// Puts the probe's member in the probe business unless they are in it, as staff do by hand: no claim, and no one
/// leaves it.
///
/// # Errors
/// The store or the audit event fails.
pub async fn join_probe_business(pool: &PgPool, member_id: Uuid) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    let business_id = business::business(&mut tx, PROBE_BUSINESS_NO).await?;
    let by = Some(("identity.synthetic_members", "the member flow probe"));
    business::place(&mut tx, business_id, member_id, by, false).await?;
    tx.commit().await?;
    Ok(())
}

/// Whether `member_id` is the member flow probe's.
///
/// # Errors
/// The store cannot be read.
pub async fn is_probe(pool: &PgPool, member_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.synthetic_member WHERE member_id = $1 AND kind = $2)",
    )
    .bind(member_id)
    .bind(PROBE)
    .fetch_one(pool)
    .await
}

#[cfg(test)]
mod tests {
    use super::kinds;

    #[test]
    fn the_kinds_are_load_temporary_and_probe() -> anyhow::Result<()> {
        assert!(kinds(None)?.is_empty());
        assert_eq!(
            kinds(Some(r#"{"1":"load","2":"temporary","3":"probe"}"#))?.len(),
            3
        );
        assert!(kinds(Some(r#"{"1":"staff"}"#)).is_err());
        assert!(kinds(Some("[]")).is_err());
        Ok(())
    }
}
