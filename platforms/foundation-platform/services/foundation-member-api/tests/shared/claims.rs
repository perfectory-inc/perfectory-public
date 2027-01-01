//! A claim made, placed and decided, as the tests of claims do it.

use foundation_disposable_database::TestResult;
use foundation_shared_kernel::{ClaimId, MemberId, OrganizationId};
use serde_json::{json, Value};
use sqlx::PgPool;

use super::service::{member, verified, Rig};

pub const ONE: &str = "합성 대표";
pub const OTHER: &str = "합성 둘째";
pub const CLAIMS: &str = "/v1/me/claims";

/// A claim to the business `number` whose 대표 is `name`, with the certificate's other values as the tax office has them.
pub fn business(number: &str, name: &str) -> Value {
    json!({
        "kind": "business", "registration_number": number, "opened_on": "2020-01-01", "representative_name": name,
        "trade_name": "합성 상회", "address": "예시도 예시시 예시로 99, 3층 301호",
    })
}

/// `claim` with `fields` in place of its own.
pub fn with(mut claim: Value, fields: &[(&str, Value)]) -> Value {
    for (name, value) in fields {
        claim[*name] = value.clone();
    }
    claim
}

/// The claim in an answer: its state and what its member is to do next.
pub fn told(answer: &(u16, Value)) -> (u16, &str, &str) {
    let word = |name: &str| answer.1[name].as_str().unwrap_or_default();
    (answer.0, word("state"), word("next_step"))
}

/// The claim an answer is of.
pub fn claim_id(answer: &Value) -> TestResult<ClaimId> {
    Ok(answer["claim_id"].as_str().ok_or("no claim")?.parse()?)
}

/// The organization the claim in an answer put its member in.
pub fn organization_id(answer: &Value) -> TestResult<OrganizationId> {
    Ok(answer["organization_id"]
        .as_str()
        .ok_or("no organization")?
        .parse()?)
}

/// The lane places the claim `claim` made at `place_id`, or cannot place it.
pub async fn placed(pool: &PgPool, claim: &Value, place_id: Option<&str>) -> TestResult {
    sqlx::query(
        "UPDATE member.claim SET placed_at = now(), place_id = $2, \
                unresolved_reason = CASE WHEN $2 IS NULL THEN 'unresolved' END WHERE claim_id = $1",
    )
    .bind(claim_id(claim)?)
    .bind(place_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// A member who signs in as `sub` and verified as `name`: their token and id.
pub async fn person(rig: &Rig, sub: &str, name: &str) -> TestResult<(String, MemberId)> {
    let member_id = member(&rig.admin, sub, name).await?;
    verified(&rig.admin, member_id, Some(name)).await?;
    Ok((rig.member(sub)?, member_id))
}

/// The members of the business `number` now, in order of id.
pub async fn holders(pool: &PgPool, number: &str) -> TestResult<Vec<MemberId>> {
    Ok(sqlx::query_scalar(
        "SELECT m.member_id FROM member.membership_current m JOIN member.organization o USING (organization_id) \
         WHERE (o.kind = 'brokerage' AND o.registration_number = $1) \
            OR EXISTS (SELECT FROM member.workplace w \
                        WHERE w.organization_id = o.organization_id AND w.registration_number = $1) ORDER BY 1",
    )
    .bind(number)
    .fetch_all(pool)
    .await?)
}

/// `path`'s claim as staff see it now, decided as `decision` says.
pub async fn decide(
    rig: &Rig,
    staff: &str,
    path: &str,
    mut decision: Value,
) -> TestResult<(u16, Value)> {
    let (_, seen) = rig.get(staff, path).await?;
    decision["fingerprint"] = seen["fingerprint"].clone();
    decision["note"] = json!("합성 메모");
    rig.post(staff, path, decision).await
}
