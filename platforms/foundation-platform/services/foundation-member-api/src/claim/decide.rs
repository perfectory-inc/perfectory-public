//! What a claim to a business comes to once the roster lane has placed its address, and one to an office once the roster
//! has it ([`super::office`]).
//!
//! What [`super::rules::decide`] asks is found out here, each earlier representative asked of the tax office again, and
//! the outcome written.
//!
//! Nothing outside is waited for with a transaction open: what was found is looked at again before it is written.

use std::sync::Arc;
use std::time::Duration;

use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use chrono::Utc;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::{
    compare::{says, whose, Whose},
    rules::{self, Building, Found, Outcome},
    store::{self, Asked, Basis, Earlier, Met, Move, Row, NAME},
    RefusalReason, StillRepresents,
};
use crate::{
    document::{self, Field},
    identity::{compact, name_hash, name_is, NameIs},
    membership::{
        rules::JoinRefusal,
        store::{self as places, By, Change, NewPlace},
        EndedReason, Role, VerifiedThrough,
    },
    nts::{self, BusinessRegistry, Registered},
    organization::{store::named, Kind},
    vault::Vault,
    Queries,
};

/// What a decision asks.
#[derive(Clone)]
pub struct Decider {
    /// The store.
    pub pool: PgPool,
    /// The words of a broker office.
    pub queries: Arc<Queries>,
    /// Opens the names claims keep.
    pub vault: Arc<dyn Vault>,
    /// The roster of the broker offices.
    pub roster: VerifyRealEstateBroker,
    /// The tax office; none without its key, and no earlier representative can be asked of.
    pub registry: Option<Arc<dyn BusinessRegistry>>,
}

/// What a claim's certificate says beside the tax office.
struct Photo {
    /// The tax office did not confirm every field, and it is another business's.
    another: bool,
    /// It says each field the tax office did not confirm as the claim does.
    says_the_rest: bool,
    /// Its first 업태 and 종목, when the tax office confirmed neither and it is the claimed business's.
    kinds: Vec<String>,
}

/// How often the claims to decide are looked for: the lane places one within minutes, so seconds more are nothing to a
/// member watching '확인 중'.
const EVERY: Duration = Duration::from_secs(15);

impl JoinRefusal {
    /// Why the claim that meets it is refused.
    pub(super) const fn reason(self) -> RefusalReason {
        match self {
            Self::NotOpen => RefusalReason::NotOpen,
            Self::InOtherKind => RefusalReason::InOtherKind,
            // They left or were suspended since they claimed.
            Self::NotActing => RefusalReason::Other,
        }
    }
}

impl Decider {
    /// Decides the claims that can be while the service runs; one that fails is tried again at the next pass.
    pub async fn run(self) {
        let mut every = tokio::time::interval(EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            match self.pass().await {
                Ok(0) => {}
                Ok(decided) => tracing::info!(decided, "claims decided"),
                Err(error) => {
                    tracing::warn!(error = format!("{error:#}"), "claims were not decided");
                }
            }
        }
    }

    /// Decides each claim whose address is placed, or whose office came on the roster or did not in time: how many were.
    ///
    /// # Errors
    /// The claims cannot be read.
    pub async fn pass(&self) -> anyhow::Result<usize> {
        let ready = {
            let mut tx = self.pool.acquire().await?;
            let mut ready = store::placed(&mut tx).await?;
            ready.extend(store::listed(&mut tx, self.queries.claim_roster_days).await?);
            ready
        };
        let mut decided = 0;
        for claim in ready {
            let one = match claim.kind {
                Kind::Business => self.one(&claim).await,
                Kind::Brokerage => self.office(&claim).await,
            };
            match one {
                Ok(true) => decided += 1,
                // Something moved while the tax office was asked: the next pass sees it.
                Ok(false) => {}
                Err(error) => tracing::warn!(
                    claim_id = %claim.claim_id,
                    error = format!("{error:#}"),
                    "a claim was not decided"
                ),
            }
        }
        Ok(decided)
    }

    async fn one(&self, claim: &Row) -> anyhow::Result<bool> {
        let (found, met) = self.found(claim).await?;
        let refused = matches!(rules::decide(&found), Outcome::Refuse(_));
        // A refused claim ends no one, so no one is asked of.
        let earlier = if refused {
            Vec::new()
        } else {
            self.earlier(claim).await?
        };
        let asked = self.ask(claim, &earlier).await;
        let says: Vec<StillRepresents> = asked.iter().map(|one| one.still_represents).collect();
        let outcome = rules::decide(&Found {
            earlier: &says,
            ..found
        });
        let basis = Basis {
            met,
            representatives: &asked,
            reading_ids: Vec::new(),
        };
        let mut tx = self.pool.begin().await?;
        if !hold_unchanged(&mut tx, claim, &earlier).await? {
            return Ok(false);
        }
        let decided = match outcome {
            Outcome::Wait(reason) => {
                store::decide(
                    &mut tx,
                    claim.claim_id,
                    Move::Wait(reason),
                    &basis,
                    By::Service,
                )
                .await?
            }
            Outcome::Refuse(reason) => {
                store::decide(
                    &mut tx,
                    claim.claim_id,
                    Move::Refuse(reason),
                    &basis,
                    By::Service,
                )
                .await?
            }
            Outcome::Join => {
                let ending: Vec<Uuid> = asked
                    .iter()
                    .filter(|one| one.still_represents == StillRepresents::No)
                    .map(|one| one.member_id)
                    .collect();
                match admit(&mut tx, claim, &ending, VerifiedThrough::Nts, By::Service).await? {
                    Ok(organization_id) => {
                        store::decide(
                            &mut tx,
                            claim.claim_id,
                            Move::Join(organization_id),
                            &basis,
                            By::Service,
                        )
                        .await?
                    }
                    Err(refusal) => {
                        // What `admit` wrote goes back.
                        tx.rollback().await?;
                        tx = self.pool.begin().await?;
                        places::hold(&mut tx, claim.member_id).await?;
                        store::decide(
                            &mut tx,
                            claim.claim_id,
                            Move::Refuse(refusal.reason()),
                            &basis,
                            By::Service,
                        )
                        .await?
                    }
                }
            }
        };
        tx.commit().await?;
        Ok(decided)
    }

    /// What the store and the roster say of `claim`, the earlier representatives aside, and the roster office it met.
    async fn found(&self, claim: &Row) -> anyhow::Result<(Found<'static>, Option<Met>)> {
        let name = match &claim.representative_name {
            Some(sealed) => Some(
                self.vault
                    .open(claim.member_id, NAME, claim.claim_id, sealed)
                    .await?,
            ),
            None => None,
        };
        let theirs = match &name {
            Some(name) => {
                let hash = name_hash(self.vault.as_ref(), name).await?;
                name_is(&self.pool, claim.member_id, &hash).await?
            }
            None => NameIs::Theirs,
        };
        let delegated = claim.power_of_attorney_id.is_some();
        let photo = self.photo(claim).await?;
        let mut reads = self.pool.acquire().await?;
        let named_offices = match &name {
            Some(name) => store::named_offices(&mut reads, &compact(name)).await?,
            None => Vec::new(),
        };
        let test_member: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM member.synthetic_member WHERE member_id = $1)",
        )
        .bind(claim.member_id)
        .fetch_one(&mut *reads)
        .await?;
        let by_name = claim
            .trade_name
            .as_deref()
            .is_some_and(|trade_name| self.queries.broker_words(trade_name));
        // 업태·종목 say whether it is a broker office's: the tax office's, else what its own certificate says.
        let broker_sector = [&claim.sector, &claim.item]
            .into_iter()
            .flatten()
            .chain(&photo.kinds)
            .any(|kind| self.queries.broker_sector(kind));
        let office = match &claim.place_id {
            Some(place_id) => {
                self.queries
                    .broker_office(
                        &mut reads,
                        place_id,
                        claim.address_unit.as_deref(),
                        by_name,
                        &named_offices,
                    )
                    .await?
            }
            None => None,
        };
        let building = match (&claim.place_id, &office) {
            (None, _) => Building::Unplaced,
            (Some(_), None) => Building::NoOffice,
            (Some(_), Some(met)) if met.by == "trade_name" => Building::OfficeOfThatName,
            (Some(_), Some(_)) => Building::OfficeOfThatPerson,
        };
        let met = if broker_sector {
            Some(Met {
                office: None,
                by: "sector",
            })
        } else {
            office
        };
        let found = Found {
            broker_sector,
            building,
            broker_signs: by_name || !named_offices.is_empty(),
            delegated,
            co_representative: !delegated && theirs == NameIs::Another,
            test_member,
            another_certificate: photo.another,
            unconfirmed: !photo.says_the_rest,
            earlier: &[],
        };
        Ok((found, met))
    }

    /// What the certificate of `claim` says of what the tax office did not confirm.
    async fn photo(&self, claim: &Row) -> anyhow::Result<Photo> {
        let confirmed = claim.unconfirmed.is_empty();
        let no_kinds = claim.sector.is_none() && claim.item.is_none();
        let read = match claim.certificate_id {
            Some(id) if !confirmed || no_kinds => {
                let vault = self.vault.as_ref();
                document::store::values(&self.pool, vault, claim.member_id, id).await?
            }
            _ => document::values::Values::default(),
        };
        let floor = self.queries.certificate_confidence_floor;
        let whose = whose(&read, &claim.registration_number, floor);
        let claimed = |field: &Field| match field {
            Field::TradeName => claim.trade_name.as_deref(),
            Field::Address => claim.address.as_deref(),
            Field::CorporateRegistrationNumber => claim.corporate_registration_number.as_deref(),
            _ => None,
        };
        let mut unconfirmed = claim.unconfirmed.iter();
        let kinds = if whose == Whose::Theirs && no_kinds {
            [Field::Sector, Field::Item]
                .into_iter()
                .filter_map(|field| read.of(field).next().map(str::to_owned))
                .collect()
        } else {
            Vec::new()
        };
        Ok(Photo {
            another: !confirmed && whose == Whose::Another,
            says_the_rest: confirmed
                || (whose == Whose::Theirs
                    && unconfirmed
                        .all(|field| claimed(field).is_some_and(|text| says(&read, *field, text)))),
            kinds,
        })
    }

    /// Who represents the business of `claim` now.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn earlier(&self, claim: &Row) -> sqlx::Result<Vec<Earlier>> {
        let mut reads = self.pool.acquire().await?;
        store::earlier(&mut reads, claim).await
    }

    /// What the tax office says now of each of `earlier`: asked with their own name beside the number and the opening
    /// date it just confirmed, and nothing it may not have.
    pub async fn ask(&self, claim: &Row, earlier: &[Earlier]) -> Vec<Asked> {
        let mut answers = Vec::with_capacity(earlier.len());
        for one in earlier {
            let still_represents = self.asks(claim, one).await;
            answers.push(Asked {
                member_id: one.member_id,
                still_represents,
                asked_at: (still_represents != StillRepresents::CannotAsk).then(Utc::now),
                ended_for: None,
            });
        }
        answers
    }

    async fn asks(&self, claim: &Row, one: &Earlier) -> StillRepresents {
        let (Some(registry), Some(claim_id), Some(sealed), Some(opened_on)) = (
            &self.registry,
            one.claim_id,
            &one.representative_name,
            claim.opened_on,
        ) else {
            return StillRepresents::CannotAsk;
        };
        let answer = async {
            let name = self
                .vault
                .open(one.member_id, NAME, claim_id, sealed)
                .await?;
            registry
                .validate(&nts::Asked {
                    business_no: &claim.registration_number,
                    start_date: opened_on,
                    name: &name,
                    trade_name: "",
                    address: "",
                    sector: "",
                    item: "",
                    corp_no: "",
                })
                .await
        }
        .await;
        match answer {
            Ok(Registered::Open | Registered::Suspended | Registered::Closed) => {
                StillRepresents::Yes
            }
            Ok(Registered::NoMatch) => StillRepresents::No,
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "an earlier representative could not be asked of"
                );
                StillRepresents::NoAnswer
            }
        }
    }
}

/// Holds the business, the claimant and the earlier representatives still, always in one order, and says whether they are
/// who they were when `earlier` was read: none then may be one now, whom nobody asked of.
///
/// # Errors
/// The store cannot be read.
pub(super) async fn hold_unchanged(
    tx: &mut PgConnection,
    claim: &Row,
    earlier: &[Earlier],
) -> sqlx::Result<bool> {
    places::hold_business(tx, &claim.registration_number).await?;
    let mut members: Vec<Uuid> = earlier.iter().map(|one| one.member_id).collect();
    members.push(claim.member_id);
    members.sort_unstable();
    for member_id in members {
        places::hold(tx, member_id).await?;
    }
    let now = store::earlier(tx, claim).await?;
    let who = |all: &[Earlier]| -> Vec<(Uuid, i32)> {
        all.iter().map(|one| (one.member_id, one.version)).collect()
    };
    Ok(who(&now) == who(earlier))
}

/// Puts the member of `claim` in its organization and ends the representatives `ending`, each told. The caller rolls back
/// what was written when it is refused.
///
/// # Errors
/// The store cannot be written.
pub(super) async fn admit(
    tx: &mut PgConnection,
    claim: &Row,
    ending: &[Uuid],
    verified_through: VerifiedThrough,
    by: By<'_>,
) -> sqlx::Result<Result<Uuid, JoinRefusal>> {
    let organization_id = named(tx, Kind::Business, None, &claim.registration_number).await?;
    // The tax office said it is open when it confirmed the claim, later than what is kept of it.
    sqlx::query(
        "INSERT INTO member.nts_standing (organization_id, standing, checked_at) \
         SELECT $1, 'open', $2 WHERE $3 AND 'open' IS DISTINCT FROM (SELECT standing FROM member.nts_standing \
              WHERE organization_id = $1 ORDER BY checked_at DESC LIMIT 1) \
           AND NOT EXISTS (SELECT FROM member.nts_standing WHERE organization_id = $1 AND checked_at >= $2)",
    )
    .bind(organization_id)
    .bind(claim.recorded_at)
    .bind(verified_through == VerifiedThrough::Nts)
    .execute(&mut *tx)
    .await?;
    let place = NewPlace {
        organization_id,
        member_id: claim.member_id,
        role: Role::Representative,
        verified_through,
        roster_person_id: None,
        claim_id: Some(claim.claim_id),
        by,
    };
    if let Err(refusal) = places::join(tx, &place).await? {
        return Ok(Err(refusal));
    }
    for member_id in ending {
        let ended = Change::End(EndedReason::Replaced);
        if places::change(tx, organization_id, *member_id, ended, by).await? {
            let verified_by = if verified_through == VerifiedThrough::Nts {
                "nts"
            } else {
                "staff"
            };
            store::tell(
                tx,
                *member_id,
                "business_taken_over",
                ("business", organization_id),
                Some(serde_json::json!({ "verified_by": verified_by })),
            )
            .await?;
        }
    }
    Ok(Ok(organization_id))
}

impl Queries {
    /// Whether `trade_name`, its spaces removed, holds a word of a broker office's name (x-member.broker_office).
    fn broker_words(&self, trade_name: &str) -> bool {
        let compact = compact(trade_name);
        self.broker_office_words
            .iter()
            .any(|word| compact.contains(word.as_str()))
    }

    /// Whether a 업태 or 종목, its spaces removed, is a broker office's (`x-member.broker_office.sector_words`).
    fn broker_sector(&self, kind: &str) -> bool {
        let compact = compact(kind);
        self.broker_sector_words
            .iter()
            .any(|word| compact.contains(word.as_str()))
    }

    /// The open roster office in the building `place_id` that makes a claim at `unit` a broker office's.
    ///
    /// Any, when its trade name holds a word (`by_name`); else one whose 대표 is the person (among `named`) and whose
    /// 동·층·호 may be the claim's ([`units_may_meet`]).
    async fn broker_office(
        &self,
        reads: &mut PgConnection,
        place_id: &str,
        unit: Option<&str>,
        by_name: bool,
        named: &[String],
    ) -> sqlx::Result<Option<Met>> {
        let offices: Vec<(String, String, Option<String>, bool)> = sqlx::query_as(
            "SELECT sigungu_code, registration_no, address_unit, sigungu_code || ':' || registration_no = ANY ($3) \
             FROM member.real_estate_broker_office \
             WHERE retired_by_load_id IS NULL AND status_name = $1 AND place_id = $2 \
             ORDER BY sigungu_code, registration_no",
        )
        .bind(&self.broker_office_open)
        .bind(place_id)
        .bind(named)
        .fetch_all(&mut *reads)
        .await?;
        let met = offices.into_iter().find(|(_, _, office_unit, is_named)| {
            by_name || (*is_named && units_may_meet(unit, office_unit.as_deref()))
        });
        Ok(met.map(|(sigungu_code, registration_number, _, _)| Met {
            office: Some((sigungu_code, registration_number)),
            by: if by_name {
                "trade_name"
            } else {
                "representative"
            },
        }))
    }
}

/// Whether two 동·층·호 (`catalog_domain::unit_key`'s form, `101동 2층 201호`) may be one office's: they differ only when
/// both name a 호, or both a 동, and those differ; a 층 alone, or a unit on one side only, never sets them apart.
fn units_may_meet(claim: Option<&str>, office: Option<&str>) -> bool {
    ['호', '동']
        .into_iter()
        .all(|mark| match (part(claim, mark), part(office, mark)) {
            (Some(one), Some(other)) => one == other,
            _ => true,
        })
}

/// Whether two 동·층·호 name anything by which they could differ ([`units_may_meet`]).
pub(super) fn units_compared(claim: Option<&str>, office: Option<&str>) -> bool {
    ['호', '동']
        .into_iter()
        .any(|mark| part(claim, mark).is_some() && part(office, mark).is_some())
}

/// The 호 or 동 of `unit`.
fn part(unit: Option<&str>, mark: char) -> Option<&str> {
    unit?.split_whitespace().find(|piece| piece.ends_with(mark))
}

#[cfg(test)]
mod tests {
    use super::{units_compared, units_may_meet};

    #[test]
    fn units_set_offices_apart_only_by_a_ho_or_a_dong_both_name() {
        assert!(units_may_meet(Some("3층 301호"), Some("3층 301호")));
        assert!(!units_may_meet(Some("3층 302호"), Some("3층 301호")));
        assert!(units_may_meet(Some("5층"), Some("3층 301호")));
        assert!(units_may_meet(None, Some("3층 301호")));
        assert!(!units_may_meet(Some("102동 3층"), Some("101동 3층 301호")));
        assert!(units_may_meet(Some("101동"), Some("101동 3층 301호")));
        assert!(units_compared(Some("101동"), Some("101동 3층 301호")));
        assert!(!units_compared(Some("3층"), Some("3층 301호")));
        assert!(!units_compared(Some("3층 301호"), None));
    }
}
