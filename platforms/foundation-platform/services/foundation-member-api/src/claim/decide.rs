//! What a claim to a business comes to, and one to an office once the roster has it ([`super::office`]).
//!
//! Where its address is, which the roster lane finds, is waited for only by a claim that may be a broker office's
//! ([`rules::needs_its_place`]): the lane stopped for a day holds up no other.
//!
//! What [`super::rules::decide`] asks is found out here, each earlier representative asked of the tax office again, and
//! the outcome written.
//!
//! A claim the tax office did not answer for is asked of again first, more and more seldom. After a day it is staff's to
//! look at, and asked of still: whichever answers first decides.
//!
//! Nothing outside is waited for with a transaction open: what was found is looked at again before it is written.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use chrono::{NaiveDate, Utc};
use foundation_shared_kernel::{ClaimId, MemberId, OrganizationId};
use serde_json::json;
use service_shell::{commit, Round};
use sqlx::{PgConnection, PgPool};

use super::{
    compare::{says, whose, Whose},
    rules::{self, Building, Found, Outcome},
    store::{self, Asked, Basis, Earlier, Met, Move, NamedOffice, Row, NAME},
    RefusalReason, StillRepresents, WaitReason,
};
use crate::{
    document::{self, addresses::AddressBook, Field},
    identity::{compact, name_is, NameIs},
    membership::{
        rules::JoinRefusal,
        store::{self as places, By, Change, NewPlace},
        EndedReason, Role, VerifiedThrough,
    },
    nts::{self, BusinessRegistry, Registered},
    organization::{self, is_corporation, is_head_office, Kind},
    place,
    tell::News,
    vault::Vault,
    AppState, Queries,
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
    /// Says which 시군구 an address is in; none without the data API's URL, and a claim with a broker's sign waits for the
    /// lane.
    pub addresses: Option<Arc<AddressBook>>,
    /// The claims found to wait for the lane: they are not looked at again before it placed them, and each pass forgets
    /// those that wait no more.
    pub for_the_lane: Arc<Mutex<BTreeSet<ClaimId>>>,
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
const DECIDES: Round = Round {
    name: "member.claims",
    every: Duration::from_secs(15),
    late: Duration::from_mins(15),
};
/// After how many minutes a claim to a business nobody decided is late: the lane and the reading take a few.
const LATE_MINUTES: i32 = 30;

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
    /// What the service of `state` decides with.
    #[must_use]
    pub fn of(state: &AppState) -> Self {
        Self {
            pool: state.pool.clone(),
            queries: state.queries.clone(),
            vault: state.vault.clone(),
            roster: state.broker.clone(),
            registry: state.registry.clone(),
            addresses: state.addresses.clone(),
            for_the_lane: Arc::default(),
        }
    }

    /// Decides the claims that can be while the service runs; one that fails is tried again at the next pass, and one that is
    /// late is said once in an ERROR line, which the alarm counts.
    pub async fn run(self) {
        let said = Mutex::new(BTreeSet::new());
        let decide = || async {
            let decided = self.pass().await;
            let late = self.late().await?;
            {
                let mut said = said.lock().unwrap_or_else(PoisonError::into_inner);
                for (claim_id, placed) in late.difference(&said) {
                    tracing::error!(%claim_id, placed, "a claim is still not decided");
                }
                *said = late;
            }
            let decided = decided?;
            Ok((decided > 0).then(|| json!({ "decided": decided })))
        };
        DECIDES.run(self.pool.clone(), decide).await;
    }

    /// The claims to a business that are late, and whether the address of each is placed.
    ///
    /// # Errors
    /// The claims cannot be read.
    pub async fn late(&self) -> sqlx::Result<BTreeSet<(ClaimId, bool)>> {
        store::late(&mut *self.pool.acquire().await?, LATE_MINUTES).await
    }

    /// Asks the tax office again of each claim it is time to, until it does not answer once: it then answers no one, and is
    /// asked by one claim a pass, so its day's quota lasts however many wait. How many it refused.
    ///
    /// # Errors
    /// The claims cannot be read.
    async fn ask_again_of_the_silent(&self) -> anyhow::Result<usize> {
        let mut refused = 0;
        let Some(registry) = self.registry.as_deref() else {
            return Ok(refused);
        };
        loop {
            let claim = store::to_ask(&mut *self.pool.acquire().await?).await?;
            let Some(claim) = claim else {
                return Ok(refused);
            };
            match self.ask_again(registry, &claim).await {
                Ok(so) => refused += usize::from(so),
                Err(error) => {
                    tracing::warn!(
                        claim_id = %claim.claim_id,
                        error = format!("{error:#}"),
                        "the tax office did not answer for a claim again"
                    );
                    return Ok(refused);
                }
            }
        }
    }

    /// Leaves to staff the claims the tax office has not answered for in a day: how many.
    ///
    /// # Errors
    /// The claims cannot be read or written.
    async fn leave_the_silent_to_staff(&self) -> anyhow::Result<usize> {
        let silent = store::unanswered_for_a_day(&mut *self.pool.acquire().await?).await?;
        let mut left = 0;
        for (claim_id, member_id) in silent {
            let mut tx = self.pool.begin().await?;
            places::hold(&mut tx, member_id).await?;
            let to = Move::Wait(WaitReason::TaxOfficeSilent);
            let moved =
                store::decide(&mut tx, claim_id, to, &Basis::default(), By::Service).await?;
            commit(tx).await?;
            left += usize::from(moved);
        }
        Ok(left)
    }

    /// Decides each claim that can be, and each whose office came on the roster or did not in time: how many were.
    ///
    /// # Errors
    /// The claims cannot be read.
    pub async fn pass(&self) -> anyhow::Result<usize> {
        let refused = self.ask_again_of_the_silent().await?;
        let mut decided = refused + self.leave_the_silent_to_staff().await?;
        let ready = {
            let mut tx = self.pool.acquire().await?;
            let known: Vec<ClaimId> = {
                let known = self.for_the_lane.lock();
                known
                    .unwrap_or_else(PoisonError::into_inner)
                    .iter()
                    .copied()
                    .collect()
            };
            let for_the_lane = store::not_placed(&mut tx, &known).await?;
            self.for_the_lane
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|claim_id| for_the_lane.contains(claim_id));
            let mut ready = store::undecided(&mut tx, &for_the_lane).await?;
            ready.extend(store::listed(&mut tx, self.queries.claim_roster_days).await?);
            ready
        };
        for claim in ready {
            let one = match claim.kind {
                Kind::Business => self.one(&claim).await,
                Kind::Brokerage => self.office(&claim).await,
            };
            match one {
                Ok(true) => {
                    decided += 1;
                    // `placed` tells how many claims to a business the lane is waited for.
                    tracing::info!(
                        claim_id = %claim.claim_id,
                        kind = ?claim.kind,
                        placed = claim.placed,
                        "a claim was decided"
                    );
                }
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
        if !claim.placed && rules::needs_its_place(&found) {
            self.for_the_lane
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(claim.claim_id);
            return Ok(false);
        }
        // A refused claim joins nothing and ends no one, so no one is asked of.
        if let Outcome::Refuse(reason) = rules::decide(&found) {
            let basis = Basis {
                met,
                ..Basis::default()
            };
            return self.refuse(claim, reason, &basis).await;
        }
        let company = self.company(claim).await?;
        let earlier = self.earlier(claim, &company).await?;
        let asked = self.ask(claim, &company, &earlier).await?;
        let says: Vec<StillRepresents> = asked.iter().map(|one| one.still_represents).collect();
        let outcome = rules::decide(&Found {
            earlier: &says,
            not_at_head_office: !self.heads(claim, &company).await?,
            ..found
        });
        let basis = Basis {
            met,
            representatives: &asked,
            reading_ids: Vec::new(),
        };
        let mut tx = self.pool.begin().await?;
        if !hold_unchanged(&mut tx, claim, &company, &earlier).await? {
            return Ok(false);
        }
        let to = match outcome {
            Outcome::Wait(reason) => Move::Wait(reason),
            Outcome::Refuse(reason) => Move::Refuse(reason),
            Outcome::Join => {
                let ending: Vec<MemberId> = asked
                    .iter()
                    .filter(|one| one.still_represents == StillRepresents::No)
                    .map(|one| one.member_id)
                    .collect();
                let nts = VerifiedThrough::Nts;
                match admit(&mut tx, claim, &company, &ending, nts, By::Service).await? {
                    Ok(organization_id) => Move::Join(organization_id),
                    Err(refusal) => {
                        // What `admit` wrote goes back.
                        tx.rollback().await?;
                        return self.refuse(claim, refusal.reason(), &basis).await;
                    }
                }
            }
        };
        if !store::decide(&mut tx, claim.claim_id, to, &basis, By::Service).await? {
            // Taken back while the tax office was asked: what `admit` wrote goes back too.
            tx.rollback().await?;
            return Ok(false);
        }
        if let Move::Join(organization_id) = to {
            review(&mut tx, organization_id, &earlier, &asked).await?;
        }
        store::tell_decided(&mut tx, (claim.claim_id, claim.member_id), to, "nts").await?;
        commit(tx).await?;
        Ok(true)
    }

    async fn refuse(
        &self,
        claim: &Row,
        reason: RefusalReason,
        basis: &Basis<'_>,
    ) -> anyhow::Result<bool> {
        let mut tx = self.pool.begin().await?;
        places::hold(&mut tx, claim.member_id).await?;
        let to = Move::Refuse(reason);
        let refused = store::decide(&mut tx, claim.claim_id, to, basis, By::Service).await?;
        if refused {
            store::tell_decided(&mut tx, (claim.claim_id, claim.member_id), to, "nts").await?;
        }
        commit(tx).await?;
        Ok(refused)
    }

    /// What the store and the roster say of `claim`, the earlier representatives aside, and the roster office it met.
    async fn found(&self, claim: &Row) -> anyhow::Result<(Found<'static>, Option<Met>)> {
        let name = match &claim.representative_name {
            Some(sealed) => Some(
                self.vault
                    .open(claim.member_id, NAME, claim.claim_id.as_uuid(), sealed)
                    .await?,
            ),
            None => None,
        };
        let theirs = match &name {
            Some(name) => name_is(&self.pool, self.vault.as_ref(), claim.member_id, name).await?,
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
        drop(reads);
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
        // A broker's trade name is one's in whatever building; a name alone only where the claim's address may be.
        let named_offices = if by_name || claim.place_id.is_some() {
            named_offices
        } else {
            self.near(claim, named_offices).await
        };
        let mut reads = self.pool.acquire().await?;
        let named: Vec<String> = named_offices.into_iter().map(|office| office.key).collect();
        let office = match &claim.place_id {
            Some(place_id) => {
                self.queries
                    .broker_office(
                        &mut reads,
                        place_id,
                        claim.address_unit.as_deref(),
                        by_name,
                        &named,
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
            broker_signs: by_name || !named.is_empty(),
            delegated,
            co_representative: !delegated && theirs == NameIs::Another,
            test_member,
            another_certificate: photo.another,
            unconfirmed: !photo.says_the_rest,
            not_at_head_office: false,
            earlier: &[],
        };
        Ok((found, met))
    }

    /// Those of `offices` that may be where `claim` is: in the 시군구 of its address, or all when that is not known.
    ///
    /// Two addresses in different 시군구 are not one building. The code is today's on both sides; an office placed before
    /// its 시군구 changed codes is still known by its place.
    async fn near(&self, claim: &Row, offices: Vec<NamedOffice>) -> Vec<NamedOffice> {
        let (Some(addresses), Some(address), false) =
            (&self.addresses, &claim.address, offices.is_empty())
        else {
            return offices;
        };
        match addresses.whereabouts(address).await {
            Ok(Some(there)) => offices
                .into_iter()
                .filter(|office| {
                    office.sigungu_code == there.sigungu_code
                        || (office.place_id.as_ref())
                            .is_some_and(|place_id| there.place_ids.contains(place_id))
                })
                .collect(),
            Ok(None) => offices,
            Err(error) => {
                tracing::warn!(%error, "the address of a claim was not looked for");
                offices
            }
        }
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

    /// The business `claim` is of, when the store says there is one already.
    ///
    /// # Errors
    /// The store cannot be read.
    pub(super) async fn held(&self, claim: &Row) -> sqlx::Result<Company> {
        let mut reads = self.pool.acquire().await?;
        let held = store::business(&mut reads, claim).await?;
        Ok(Company { held, same: None })
    }

    /// The business `claim` would join.
    ///
    /// The corporation of a claimant who already represents one without a number, when the tax office says that one has
    /// the number it confirmed of the claim.
    ///
    /// # Errors
    /// The store cannot be read, or the tax office does not answer: two businesses of one corporation cannot be made one
    /// later.
    pub(super) async fn company(&self, claim: &Row) -> anyhow::Result<Company> {
        let company = self.held(claim).await?;
        let (None, Some(corporation)) = (company.held, claim.corporation()) else {
            return Ok(company);
        };
        let mut reads = self.pool.acquire().await?;
        let unnumbered = store::unnumbered(&mut reads, claim.member_id).await?;
        drop(reads);
        for one in unnumbered {
            let said = self
                .represents(
                    (claim.member_id, one.claim_id, &one.representative_name),
                    (&one.registration_number, one.opened_on),
                    corporation,
                )
                .await;
            anyhow::ensure!(
                said != StillRepresents::NoAnswer,
                "the claimant's other corporation could not be asked of"
            );
            if said == StillRepresents::Yes {
                return Ok(Company {
                    held: None,
                    same: Some(one.organization_id),
                });
            }
        }
        Ok(company)
    }

    /// Who represents `company` now beside the claimant.
    ///
    /// # Errors
    /// The store cannot be read.
    pub(super) async fn earlier(
        &self,
        claim: &Row,
        company: &Company,
    ) -> sqlx::Result<Vec<Earlier>> {
        let mut reads = self.pool.acquire().await?;
        store::earlier(&mut reads, company.organization_id(), claim.member_id).await
    }

    /// Whether the claimant may join `company` by their number alone.
    ///
    /// Another workplace of a corporation than its head office may name a manager of its own, so the tax office must hold
    /// them as the head office's 대표 too. With no head office claimed yet, the number is all there is: it joins the
    /// business it is the workplace of, and no other.
    async fn heads(&self, claim: &Row, company: &Company) -> anyhow::Result<bool> {
        let number = &claim.registration_number;
        let (Some(organization_id), true) = (
            company.organization_id(),
            is_corporation(number) && !is_head_office(number),
        ) else {
            return Ok(true);
        };
        let mut reads = self.pool.acquire().await?;
        if places::role(&mut reads, organization_id, claim.member_id)
            .await?
            .is_some()
        {
            return Ok(true);
        }
        let head_office = store::head_office(&mut reads, organization_id).await?;
        let its_workplace = organization::store::of_workplace(&mut reads, number)
            .await?
            .is_some();
        drop(reads);
        Ok(match (head_office, &claim.representative_name) {
            (None, _) => its_workplace,
            (Some((head_office, Some(opened_on))), Some(name)) => {
                let who = (claim.member_id, claim.claim_id, name.as_slice());
                // A closed or merged one's record says who was its 대표, not who is.
                matches!(
                    self.registered(who, (&head_office, opened_on), "").await,
                    Some(Ok(Registered::Open | Registered::Suspended))
                )
            }
            (Some(_), _) => false,
        })
    }

    /// What the tax office says now of each of `earlier`: asked with their own name beside the number and the opening
    /// date they claimed by, and nothing it may not have.
    ///
    /// # Errors
    /// The store cannot be read.
    pub(super) async fn ask(
        &self,
        claim: &Row,
        company: &Company,
        earlier: &[Earlier],
    ) -> sqlx::Result<Vec<Asked>> {
        let head_office = match company.organization_id() {
            Some(organization_id) if !earlier.is_empty() => {
                let mut reads = self.pool.acquire().await?;
                store::head_office(&mut reads, organization_id).await?
            }
            _ => None,
        };
        let head_office = head_office
            .as_ref()
            .and_then(|(number, opened_on)| Some((number.as_str(), (*opened_on)?)));
        let mut answers = Vec::with_capacity(earlier.len());
        for one in earlier {
            let still_represents = self.asks(claim, head_office, one).await;
            answers.push(Asked {
                member_id: one.member_id,
                still_represents,
                asked_at: (still_represents != StillRepresents::CannotAsk).then(Utc::now),
                ended_for: None,
            });
        }
        Ok(answers)
    }

    async fn asks(
        &self,
        claim: &Row,
        head_office: Option<(&str, NaiveDate)>,
        one: &Earlier,
    ) -> StillRepresents {
        let (Some(claim_id), Some(name), Some(number), Some(opened_on)) = (
            one.claim_id,
            &one.representative_name,
            &one.registration_number,
            one.opened_on,
        ) else {
            return StillRepresents::CannotAsk;
        };
        let who = (one.member_id, claim_id, name.as_slice());
        let own = (number.as_str(), opened_on);
        let arrives = claim.opened_on.filter(|_| {
            is_head_office(&claim.registration_number)
                && is_corporation(number)
                && *number != claim.registration_number
        });
        let Some(opened_on) = arrives else {
            let said = self.represents(who, own, "").await;
            // Who is no longer one workplace's may be the corporation's still.
            return match head_office {
                Some(head_office) if said == StillRepresents::No && head_office.0 != number => {
                    self.represents(who, head_office, "").await
                }
                _ => said,
            };
        };
        // They came by another workplace's number before this head office was known. Its 대표 does not wait for them: with
        // no answer of them staff look at them, not at the claim.
        let there = (claim.registration_number.as_str(), opened_on);
        let said = self.represents(who, there, "").await;
        if matches!(said, StillRepresents::Yes | StillRepresents::CannotAsk) {
            return said;
        }
        let nowhere = said == StillRepresents::No
            && self.represents(who, own, "").await == StillRepresents::No;
        if nowhere {
            StillRepresents::No
        } else {
            StillRepresents::NotAtHeadOffice
        }
    }

    /// Whether the tax office holds a member's sealed `name`, kept with that claim of theirs, as the 대표 of a number with
    /// that opening date, and as `corporation`'s when it is given.
    async fn represents(
        &self,
        who: (MemberId, ClaimId, &[u8]),
        of: (&str, NaiveDate),
        corporation: &str,
    ) -> StillRepresents {
        match self.registered(who, of, corporation).await {
            None => StillRepresents::CannotAsk,
            Some(Ok(
                Registered::Open | Registered::Suspended | Registered::Closed | Registered::Merged,
            )) => StillRepresents::Yes,
            Some(Ok(Registered::NoMatch)) => StillRepresents::No,
            Some(Err(_)) => StillRepresents::NoAnswer,
        }
    }

    /// What the tax office says of that number under a member's sealed `name`, kept with that claim of theirs; none when
    /// it cannot be asked.
    async fn registered(
        &self,
        (member_id, claim_id, name): (MemberId, ClaimId, &[u8]),
        (registration_number, opened_on): (&str, NaiveDate),
        corporation: &str,
    ) -> Option<anyhow::Result<Registered>> {
        let registry = self.registry.as_ref()?;
        let answer = async {
            let name = self
                .vault
                .open(member_id, NAME, claim_id.as_uuid(), name)
                .await?;
            registry
                .validate(&nts::Asked {
                    business_no: registration_number,
                    start_date: opened_on,
                    name: &name,
                    trade_name: "",
                    address: "",
                    sector: "",
                    item: "",
                    corp_no: corporation,
                })
                .await
        }
        .await;
        if let Err(error) = &answer {
            tracing::warn!(
                error = format!("{error:#}"),
                "a representative could not be asked of"
            );
        }
        Some(answer)
    }
}

/// The business a claim would join; a new one when neither is there.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Company {
    /// The one the store says it is of ([`store::business`]).
    pub held: Option<OrganizationId>,
    /// Else the claimant's own, which the tax office says is the same corporation.
    pub same: Option<OrganizationId>,
}

impl Company {
    /// Which.
    pub const fn organization_id(self) -> Option<OrganizationId> {
        match self.held {
            Some(organization_id) => Some(organization_id),
            None => self.same,
        }
    }
}

/// Holds the business, the claimant and the earlier representatives still, always in one order, and says whether they are
/// who they were when `company` and `earlier` were read: none then may be one now, whom nobody asked of.
///
/// # Errors
/// The store cannot be read.
pub(super) async fn hold_unchanged(
    tx: &mut PgConnection,
    claim: &Row,
    company: &Company,
    earlier: &[Earlier],
) -> sqlx::Result<bool> {
    places::hold_business(tx, &claim.registration_number).await?;
    if let Some(corporation) = claim.corporation() {
        places::hold_business(tx, corporation).await?;
    }
    if let Some(organization_id) = company.organization_id() {
        places::hold_business(tx, &organization_id.to_string()).await?;
    }
    let mut members: Vec<MemberId> = earlier.iter().map(|one| one.member_id).collect();
    members.push(claim.member_id);
    members.sort_unstable();
    for member_id in members {
        places::hold(tx, member_id).await?;
    }
    if store::business(tx, claim).await? != company.held {
        return Ok(false);
    }
    if let Some(same) = company.same {
        let unnumbered = store::unnumbered(tx, claim.member_id).await?;
        if !unnumbered.iter().any(|one| one.organization_id == same) {
            return Ok(false);
        }
    }
    let now = store::earlier(tx, company.organization_id(), claim.member_id).await?;
    let who = |all: &[Earlier]| -> Vec<(MemberId, i32)> {
        all.iter().map(|one| (one.member_id, one.version)).collect()
    };
    Ok(who(&now) == who(earlier))
}

/// Puts the member of `claim` in `company`, or a new business, whose workplace its number then is, and ends the
/// representatives `ending`, each told. The caller rolls back what was written when it is refused.
///
/// # Errors
/// The store cannot be written.
pub(super) async fn admit(
    tx: &mut PgConnection,
    claim: &Row,
    company: &Company,
    ending: &[MemberId],
    verified_through: VerifiedThrough,
    by: By<'_>,
) -> sqlx::Result<Result<OrganizationId, JoinRefusal>> {
    let number = &claim.registration_number;
    let organization_id = match company.organization_id() {
        Some(organization_id) => {
            organization::store::add_workplace(tx, organization_id, number).await?;
            organization_id
        }
        None => organization::store::business(tx, number).await?,
    };
    if let Some(corporation) = claim.corporation() {
        organization::store::incorporate(tx, organization_id, corporation).await?;
    }
    // The tax office said it is open when it confirmed the claim, later than the stop or the closing kept of it.
    sqlx::query(
        "INSERT INTO member.workplace_standing (registration_number, standing, checked_at) \
         SELECT registration_number, 'open', $2 FROM (SELECT * FROM member.workplace_standing \
              WHERE registration_number = $1 ORDER BY checked_at DESC LIMIT 1) last \
         WHERE $3 AND standing IN ('paused', 'closed') AND checked_at < $2",
    )
    .bind(number)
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
            let detail = Some(serde_json::json!({ "verified_by": verified_by }));
            News::BusinessTakenOver
                .tell(tx, *member_id, organization_id.as_uuid(), detail)
                .await?;
        }
    }
    Ok(Ok(organization_id))
}

/// Leaves to staff the claim of each of `earlier` who stays in `organization_id`, whose head office came, and whom the
/// tax office does not have there.
///
/// # Errors
/// The store cannot be written.
pub(super) async fn review(
    tx: &mut PgConnection,
    organization_id: OrganizationId,
    earlier: &[Earlier],
    asked: &[Asked],
) -> anyhow::Result<()> {
    let unsure = asked.iter().filter(|one| {
        one.still_represents == StillRepresents::NotAtHeadOffice && one.ended_for.is_none()
    });
    for one in unsure {
        let claim_id = earlier
            .iter()
            .find(|earlier| earlier.member_id == one.member_id)
            .and_then(|earlier| earlier.claim_id);
        if let Some(claim_id) = claim_id {
            let to = Move::Review(organization_id);
            store::decide(tx, claim_id, to, &Basis::default(), By::Service).await?;
        }
    }
    Ok(())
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
        let there = place::same("o.place_id", "$2");
        let offices: Vec<(String, String, Option<String>, bool)> = sqlx::query_as(&format!(
            "SELECT sigungu_code, registration_no, address_unit, sigungu_code || ':' || registration_no = ANY ($3) \
             FROM member.real_estate_broker_office o \
             WHERE retired_by_load_id IS NULL AND status_name = $1 AND {there} \
             ORDER BY sigungu_code, registration_no"
        ))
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
