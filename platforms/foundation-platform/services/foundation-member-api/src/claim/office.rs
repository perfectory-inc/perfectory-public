//! A claim to a broker office: decided at once by the roster, or, while the roster has no office of that number, kept until
//! it does.

use anyhow::{anyhow, Context as _};
use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use catalog_domain::real_estate_broker::{BrokerMatch, BrokerVerifyQuery};
use serde_json::json;
use service_shell::Problem;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::{
    decide::Decider,
    file::refused,
    http::NewBrokerageClaim,
    store::{self, Basis, Move, Row, NAME},
    RefusalReason,
};
use crate::{
    identity::{name_is, NameIs},
    membership::{
        rules::JoinRefusal,
        store::{self as places, By, NewPlace},
        Role, VerifiedThrough,
    },
    organization::{self, Kind},
    refusal::Reason,
    Answer, AppState, Queries,
};

/// The role the roster's row of a person gives them: an office's 대표 represents it, a 중개보조원 assists, and every other
/// registered person (공인중개사, 중개인) is a broker.
pub fn roster_role(found: &BrokerMatch) -> Role {
    role_of(
        found.member_kind_name.as_deref(),
        found.position_name.as_deref(),
    )
}

/// The role of a person whose roster row says the 종별 `division` and the 직위 `position` ([`roster_role`]).
pub fn role_of(division: Option<&str>, position: Option<&str>) -> Role {
    if position == Some("대표") {
        Role::Representative
    } else if division == Some("중개보조원") {
        Role::Assistant
    } else {
        Role::Broker
    }
}

/// What the roster comes to for the claimant of an office.
enum Listed {
    /// It has them as the office's 대표, the office open.
    Represents(BrokerMatch),
    /// It has the office, and not so.
    Not(RefusalReason),
    /// It has no office of that number.
    NoOffice,
}

/// Asks the roster of the person and the office `query` names.
async fn listed(
    pool: &PgPool,
    queries: &Queries,
    roster: &VerifyRealEstateBroker,
    query: &BrokerVerifyQuery,
    number: &str,
) -> anyhow::Result<Listed> {
    let Some(found) = roster.execute(query).await?.found else {
        let mut reads = pool.acquire().await?;
        return Ok(if store::on_roster(&mut reads, number).await? {
            Listed::Not(RefusalReason::ValuesDiffer)
        } else {
            Listed::NoOffice
        });
    };
    Ok(
        if found.office_status_name.as_ref() != Some(&queries.broker_office_open) {
            Listed::Not(RefusalReason::NotOpen)
        } else if roster_role(&found) == Role::Representative {
            Listed::Represents(found)
        } else {
            Listed::Not(RefusalReason::NotRepresentative)
        },
    )
}

/// The office's 대표 claims it by their verified name, which the roster must have as its 대표, the office open.
pub(super) async fn claim(
    state: &AppState,
    member_id: Uuid,
    claim: &NewBrokerageClaim,
) -> Answer<Uuid> {
    let number = claim.registration_number.trim();
    let name = claim.representative_name.trim();
    let query = asked(name, number).ok_or(Reason::ValuesInvalid)?;
    let to = (Kind::Brokerage, number);
    let vault = state.vault.as_ref();
    match name_is(&state.pool, vault, member_id, name).await? {
        NameIs::Theirs => {}
        NameIs::Another => {
            return refused(state, member_id, to, RefusalReason::NameDiffers, &[]).await
        }
        NameIs::Unknown | NameIs::Unverified => return Err(Reason::NotVerified.into()),
    }
    let said = listed(&state.pool, &state.queries, &state.broker, &query, number)
        .await
        .map_err(|_| Problem::unavailable(anyhow!("the roster could not be asked")))?;
    let claim_id = Uuid::now_v7();
    let found = match said {
        Listed::Represents(found) => found,
        Listed::Not(reason) => return refused(state, member_id, to, reason, &[]).await,
        Listed::NoOffice => {
            let name = vault.seal(member_id, NAME, claim_id, name).await?;
            let mut tx = state.pool.begin().await?;
            places::hold(&mut tx, member_id).await?;
            let standing = store::standing(&mut tx, member_id, Kind::Brokerage, number).await?;
            if let Some((standing, _)) = standing {
                return Ok(standing);
            }
            // A member waits for one office at a time: another number is the one before, put right.
            for before in store::unlisted_of(&mut tx, member_id).await? {
                let over = Move::Refuse(RefusalReason::ValuesDiffer);
                let by = By::Member(member_id);
                store::decide(&mut tx, before, over, &Basis::default(), by).await?;
            }
            store::await_roster(&mut tx, claim_id, member_id, number, &name).await?;
            tx.commit().await?;
            return Ok(claim_id);
        }
    };
    let mut tx = state.pool.begin().await?;
    places::hold(&mut tx, member_id).await?;
    let organization_id = office(&mut tx, &found).await?;
    let role = places::role(&mut tx, organization_id, member_id).await?;
    if role == Some(Role::Representative) {
        if let Some(claim_id) = store::joined(&mut tx, member_id, organization_id).await? {
            return Ok(claim_id);
        }
    }
    let to = (Kind::Brokerage, found.registration_no.as_str());
    let join = Move::Join(organization_id);
    store::decided_at_once(&mut tx, claim_id, member_id, to, join, &[]).await?;
    if let Err(refusal) = join_as(&mut tx, organization_id, (claim_id, member_id), &found).await? {
        tx.rollback().await?;
        return refused(state, member_id, to, refusal.reason(), &[]).await;
    }
    tx.commit().await?;
    Ok(claim_id)
}

/// What the roster is asked of the 대표 `name` of the office `number`; none when either has not its shape.
fn asked(name: &str, number: &str) -> Option<BrokerVerifyQuery> {
    BrokerVerifyQuery::parse(name, None, Some(number))
        .ok()
        .filter(|_| number.chars().count() <= 64)
}

/// The organization of the roster's office `found`, made when there is none.
async fn office(tx: &mut PgConnection, found: &BrokerMatch) -> anyhow::Result<Uuid> {
    let sigungu_code = found
        .sigungu_code
        .as_deref()
        .context("the roster's office has no 시군구")?;
    let number = found.registration_no.as_str();
    Ok(organization::store::office(tx, sigungu_code, number).await?)
}

/// Puts the member of the claim in the office as its 대표.
async fn join_as(
    tx: &mut PgConnection,
    organization_id: Uuid,
    (claim_id, member_id): (Uuid, Uuid),
    found: &BrokerMatch,
) -> sqlx::Result<Result<(), JoinRefusal>> {
    let place = NewPlace {
        organization_id,
        member_id,
        role: Role::Representative,
        verified_through: VerifiedThrough::Roster,
        roster_person_id: found.roster_member_id,
        claim_id: Some(claim_id),
        by: By::Member(member_id),
    };
    places::join(tx, &place).await
}

impl Decider {
    /// Decides a claim whose office came on the roster, or did not in time: the claimant is told, who no longer looks.
    pub(super) async fn office(&self, claim: &Row) -> anyhow::Result<bool> {
        let (claim_id, member_id) = (claim.claim_id, claim.member_id);
        let said = self.said(claim).await?;
        let mut tx = self.pool.begin().await?;
        places::hold(&mut tx, member_id).await?;
        let mut to = Move::Refuse(RefusalReason::ValuesDiffer);
        match said {
            // Its days are over.
            Listed::NoOffice => {}
            Listed::Not(reason) => to = Move::Refuse(reason),
            Listed::Represents(found) => {
                let organization_id = office(&mut tx, &found).await?;
                let who = (claim_id, member_id);
                to = match join_as(&mut tx, organization_id, who, &found).await? {
                    Ok(()) => Move::Join(organization_id),
                    Err(refusal) => {
                        tx.rollback().await?;
                        tx = self.pool.begin().await?;
                        places::hold(&mut tx, member_id).await?;
                        Move::Refuse(refusal.reason())
                    }
                };
            }
        }
        if !store::decide(&mut tx, claim_id, to, &Basis::default(), By::Service).await? {
            return Ok(false);
        }
        let told = match to {
            Move::Join(_) => "business_claim_approved",
            Move::Wait(_) | Move::Review(_) | Move::Refuse(_) => "business_claim_refused",
        };
        let about = ("business_claim", claim_id);
        let detail = Some(json!({ "verified_by": "roster" }));
        store::tell(&mut tx, member_id, told, about, detail).await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn said(&self, claim: &Row) -> anyhow::Result<Listed> {
        let vault = self.vault.as_ref();
        let sealed = claim
            .representative_name
            .as_ref()
            .context("a claim that waits for the roster keeps its name")?;
        let name = vault
            .open(claim.member_id, NAME, claim.claim_id, sealed)
            .await?;
        // They may have verified under another name since.
        if name_is(&self.pool, vault, claim.member_id, &name).await? != NameIs::Theirs {
            return Ok(Listed::Not(RefusalReason::NameDiffers));
        }
        let number = &claim.registration_number;
        let query =
            asked(&name, number).context("a claim that waits for the roster has its shape")?;
        listed(&self.pool, &self.queries, &self.roster, &query, number).await
    }
}
