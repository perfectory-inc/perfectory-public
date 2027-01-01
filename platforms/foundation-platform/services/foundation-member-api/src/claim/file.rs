//! A member makes a claim: what the tax office says of a business now, and the claim kept as that leaves it. An office's is
//! [`super::office`]'s.
//!
//! One it does not answer for is kept as it is written, and asked of again while nobody watches ([`super::decide`]).
//!
//! No connection is held while it is asked.

use std::time::Duration;

use anyhow::{anyhow, Context as _};
use catalog_domain::real_estate_broker::unit_key;
use chrono::{Datelike as _, NaiveDate};
use foundation_shared_kernel::{ClaimId, DocumentId, MemberId};
use service_shell::{commit, commit_so_far, Problem};
use sqlx::PgPool;

use super::{
    compare::{compare, whose, Compared, Whose},
    decide::Decider,
    http::{NewBusinessClaim, NewClaim},
    office,
    store::{self, Basis, Confirmed, Move, Papers, Row, Standing, NAME},
    RefusalReason, State, WaitReason,
};
use crate::{
    document::{self, values::Values, Field},
    identity::{compact, name_is, NameIs},
    membership::store::{self as places, By},
    nts::{Asked, BusinessRegistry, NotTaken, Registered, ANSWER_WITHIN},
    organization::{has_corporate_number, is_corporation, Kind},
    refusal::Reason,
    vault::Vault,
    Answer, AppState,
};

/// Makes the claim `new` of `member_id`: the claim that stands, theirs before or made now.
///
/// # Errors
/// The claim cannot be judged: too many were refused, no name is verified, a value has not its shape, or the roster, the
/// vault or the store does not answer.
pub(crate) async fn file(state: &AppState, member_id: MemberId, new: &NewClaim) -> Answer<ClaimId> {
    let _answering = state.queries.may_claim(&state.pool, member_id).await??;
    match new {
        NewClaim::Brokerage(claim) => office::claim(state, member_id, claim).await,
        NewClaim::Business(claim) => business(state, member_id, claim).await,
    }
}

/// Takes back the claim `claim_id` of `member_id` that nobody decided yet.
///
/// # Errors
/// There is none, it was decided, or the store fails.
pub(crate) async fn withdraw(
    state: &AppState,
    member_id: MemberId,
    claim_id: ClaimId,
) -> Answer<()> {
    let mut tx = state.pool.begin().await?;
    places::hold(&mut tx, member_id).await?;
    let claim = store::one(&mut tx, claim_id)
        .await?
        .filter(|claim| claim.member_id == member_id)
        .ok_or(Reason::NoSuchClaim)?;
    // Staff look again at one whose member is in the business by it: leaving it is another thing.
    let undecided = matches!(claim.state, State::Checking | State::Waiting);
    if !undecided || claim.organization_id.is_some() {
        return Err(Reason::ClaimDecided.into());
    }
    let (why, by) = (RefusalReason::Withdrawn, By::Member(member_id));
    store::refuse_and_forget(&mut tx, claim_id, why, &[], by).await?;
    commit(tx).await?;
    Ok(())
}

/// Keeps a claim refused at once, and the fields that differ when they are why.
pub(super) async fn refused(
    state: &AppState,
    member_id: MemberId,
    to: (Kind, &str),
    reason: RefusalReason,
    differs: &[Field],
) -> Answer<ClaimId> {
    let claim_id = ClaimId::now_v7();
    let mut tx = state.pool.begin().await?;
    let refused = Move::Refuse(reason);
    store::decided_at_once(&mut tx, claim_id, member_id, to, refused, differs).await?;
    commit(tx).await?;
    Ok(claim_id)
}

/// A business claim's values, trimmed, each of the shape there could be.
struct Written<'a> {
    number: &'a str,
    opened_on: NaiveDate,
    name: &'a str,
    trade_name: &'a str,
    address: &'a str,
    sector: &'a str,
    item: &'a str,
    corporate: Option<String>,
}

impl<'a> Written<'a> {
    fn of(claim: &'a NewBusinessClaim) -> Result<Self, Reason> {
        let within = |text: &str, most: usize| (1..=most).contains(&text.chars().count());
        let plain = |text: &str| !text.chars().any(char::is_control);
        let given = |text: &'a Option<String>| text.as_deref().unwrap_or_default().trim();
        let number = claim.registration_number.trim();
        // One person's certificate has none, whatever was written.
        let corporate = claim
            .corporate_registration_number
            .as_deref()
            .filter(|_| is_corporation(number))
            .map(|written| compact(written).replace('-', ""))
            .filter(|digits| !digits.is_empty());
        let written = Self {
            number,
            opened_on: claim.opened_on,
            name: claim.representative_name.trim(),
            trade_name: claim.trade_name.trim(),
            address: claim.address.trim(),
            sector: given(&claim.sector),
            item: given(&claim.item),
            corporate,
        };
        let shaped = digits(written.number, 10)
            && written
                .corporate
                .as_deref()
                .is_none_or(|number| digits(number, 13))
            && within(written.name, 50)
            && within(written.trade_name, 200)
            && within(written.address, 300)
            && written.sector.chars().count() <= 100
            && written.item.chars().count() <= 100
            && [
                written.name,
                written.trade_name,
                written.address,
                written.sector,
                written.item,
            ]
            .into_iter()
            .all(plain)
            // The tax office takes a year of four digits.
            && (1000..=9999).contains(&written.opened_on.year());
        if !shaped {
            return Err(Reason::ValuesInvalid);
        }
        if written.corporate.is_none() && has_corporate_number(written.number) {
            return Err(Reason::CorporateNumberMissing);
        }
        Ok(written)
    }

    /// What `claim` keeps, its 대표's name opened.
    fn kept(claim: &'a Row, name: &'a str) -> Option<Self> {
        Some(Self {
            number: &claim.registration_number,
            opened_on: claim.opened_on?,
            name,
            trade_name: claim.trade_name.as_deref()?,
            address: claim.address.as_deref()?,
            sector: claim.sector.as_deref().unwrap_or_default(),
            item: claim.item.as_deref().unwrap_or_default(),
            corporate: claim.corporate_registration_number.clone(),
        })
    }

    /// The fields it has.
    fn fields(&self) -> Vec<Field> {
        let given = [
            (Field::Sector, !self.sector.is_empty()),
            (Field::Item, !self.item.is_empty()),
            (Field::CorporateRegistrationNumber, self.corporate.is_some()),
        ];
        [
            Field::RegistrationNumber,
            Field::OpenedOn,
            Field::Representative,
            Field::TradeName,
            Field::Address,
        ]
        .into_iter()
        .chain(
            given
                .into_iter()
                .filter_map(|(field, is)| is.then_some(field)),
        )
        .collect()
    }

    fn asked<'b>(&'b self, name: &'b str) -> Asked<'b> {
        Asked {
            business_no: self.number,
            start_date: self.opened_on,
            name,
            trade_name: self.trade_name,
            address: self.address,
            sector: self.sector,
            item: self.item,
            corp_no: self.corporate.as_deref().unwrap_or_default(),
        }
    }
}

/// Whether `text` is `count` digits.
pub(crate) fn digits(text: &str, count: usize) -> bool {
    text.len() == count && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether the tax office holds no business of that number, opening date and 대표.
const fn unknown(compared: &Compared) -> bool {
    matches!(compared, Compared::Differs { standing: None, .. })
}

/// The other 대표 on the certificate `read` beside the claimant; none when it has not the claimant.
fn beside<'a>(read: &'a Values, claimant: &str) -> Vec<&'a str> {
    let claimant = compact(claimant);
    let (own, others): (Vec<&str>, Vec<&str>) = read
        .of(Field::Representative)
        .partition(|name| compact(name) == claimant);
    if own.is_empty() {
        Vec::new()
    } else {
        others
    }
}

/// The most 대표 a certificate names that the tax office is asked of.
const MOST_ASKED: usize = 5;

/// Asks the tax office of `written`: when it holds none under the claimant's name, under each other 대표 of their
/// `certificate`. What it said, and the name it said it of; or why the claim is refused before it can be asked.
async fn ask(
    registry: &dyn BusinessRegistry,
    written: &Written<'_>,
    certificate: Option<&Values>,
    within: Option<Duration>,
) -> anyhow::Result<Result<(Compared, String), RefusalReason>> {
    let first = compare(registry, &written.asked(written.name), within).await?;
    if let Some(read) = certificate.filter(|_| unknown(&first)) {
        if read.representatives_missing {
            return Ok(Err(RefusalReason::RepresentativesNotShown));
        }
        for other in beside(read, written.name).into_iter().take(MOST_ASKED) {
            let said = compare(registry, &written.asked(other), within).await?;
            if !unknown(&said) {
                return Ok(Ok((said, other.to_owned())));
            }
        }
    }
    Ok(Ok((first, written.name.to_owned())))
}

/// A claim's values as the tax office matched them, and the fields it did not, for which the certificate stands.
struct Said {
    trade_name: String,
    address: String,
    /// It matched the 업태 and the 종목 too.
    kinds: bool,
    unconfirmed: Vec<Field>,
}

/// What a claim keeps of what the tax office said, or why it is refused and which fields differ. The number, the opening
/// date and the 대표 are the tax office's word alone.
fn judged(
    compared: Compared,
    written: &Written<'_>,
    certificate: Option<&Whose>,
) -> Result<Said, (RefusalReason, Vec<Field>)> {
    let (standing, said) = match (compared, certificate) {
        (
            Compared::Holds {
                standing,
                trade_name,
                address,
                kinds,
            },
            _,
        ) => {
            let unconfirmed = Vec::new();
            (
                standing,
                Said {
                    trade_name,
                    address,
                    kinds,
                    unconfirmed,
                },
            )
        }
        (
            Compared::Differs {
                standing: Some(_), ..
            },
            Some(Whose::Another),
        ) => return Err((RefusalReason::AnotherCertificate, Vec::new())),
        (
            Compared::Differs {
                fields,
                standing: Some(standing),
            },
            Some(_),
        ) => (
            standing,
            Said {
                trade_name: written.trade_name.to_owned(),
                address: written.address.to_owned(),
                kinds: false,
                unconfirmed: fields,
            },
        ),
        (Compared::Differs { fields, .. }, _) => return Err((RefusalReason::ValuesDiffer, fields)),
    };
    match standing {
        Registered::Open => Ok(said),
        // Its record says who was the 대표 when it was closed into its head office's, not who is.
        Registered::Merged => Err((RefusalReason::HeadOfficeNumber, Vec::new())),
        Registered::Suspended | Registered::Closed | Registered::NoMatch => {
            Err((RefusalReason::NotOpen, Vec::new()))
        }
    }
}

/// A claim to be asked of: what is written, and its certificate as it was read.
struct Question<'a> {
    written: Written<'a>,
    certificate: Option<Values>,
    /// An agent claims for the 대표.
    delegated: bool,
    /// Below this a value read off the certificate counts for none.
    floor: f32,
}

impl Question<'_> {
    /// What the tax office's answer makes of the claim: what is kept, and the 대표's name it is kept under; or why it is
    /// refused, and the fields that differ.
    ///
    /// # Errors
    /// It does not answer.
    async fn put(
        &self,
        registry: &dyn BusinessRegistry,
        within: Option<Duration>,
    ) -> anyhow::Result<Result<(Said, String), (RefusalReason, Vec<Field>)>> {
        let read = self.certificate.as_ref();
        let theirs = read.filter(|_| !self.delegated);
        let (compared, name) = match ask(registry, &self.written, theirs, within).await? {
            Ok(said) => said,
            Err(reason) => return Ok(Err((reason, Vec::new()))),
        };
        let whose = read.map(|read| whose(read, self.written.number, self.floor));
        let judged = judged(compared, &self.written, whose.as_ref());
        if let Err((reason, differs)) = &judged {
            // Which fields, never what they say.
            tracing::info!(?reason, ?differs, "a business claim was refused");
        }
        Ok(judged.map(|said| (said, name)))
    }

    /// What is kept of the claim under its `sealed` name: what the tax office said, or without that what is written.
    fn keeps<'b>(&'b self, said: Option<&'b Said>, sealed: &'b [u8]) -> Confirmed<'b> {
        let written = &self.written;
        let kinds = said.is_none_or(|said| said.kinds);
        let kept = |text: &'b str| (kinds && !text.is_empty()).then_some(text);
        let address = said.map_or(written.address, |said| &said.address);
        Confirmed {
            registration_number: written.number,
            opened_on: written.opened_on,
            trade_name: said.map_or(written.trade_name, |said| &said.trade_name),
            address,
            address_unit: unit_key(address),
            sector: kept(written.sector),
            item: kept(written.item),
            corporate_registration_number: written.corporate.as_deref(),
            representative_name: sealed,
            unconfirmed: said.map_or_else(|| written.fields(), |said| said.unconfirmed.clone()),
            silent: said.is_none(),
        }
    }
}

/// The papers `claim` names, each of its kind.
fn papers(claim: &NewBusinessClaim) -> Vec<(DocumentId, document::Kind)> {
    let mut papers = Vec::new();
    papers.extend(
        claim
            .certificate_id
            .map(|id| (id, document::Kind::BusinessCertificate)),
    );
    if let Some(by) = &claim.delegated {
        papers.push((by.power_of_attorney_id, document::Kind::PowerOfAttorney));
        papers.push((by.seal_certificate_id, document::Kind::SealCertificate));
    }
    papers
}

/// What the certificate `id` of `member_id` was read to say; none without one.
async fn read(
    pool: &PgPool,
    vault: &dyn Vault,
    member_id: MemberId,
    id: Option<DocumentId>,
) -> anyhow::Result<Option<Values>> {
    Ok(match id {
        Some(id) => Some(document::store::values(pool, vault, member_id, id).await?),
        None => None,
    })
}

/// A business's 대표, or a company's agent with its papers, claims it by the certificate's values; the claim then waits
/// for its address to be placed ([`super::decide`]).
///
/// The tax office must confirm the number, the opening date and the 대표. The other fields are the certificate's word when
/// the claim comes with one: the photo is compared once it is read. When it does not answer, the claim is kept as it is
/// written, over the one it did not answer for before.
async fn business(
    state: &AppState,
    member_id: MemberId,
    claim: &NewBusinessClaim,
) -> Answer<ClaimId> {
    let written = Written::of(claim)?;
    let to = (Kind::Business, written.number);
    let mut reads = state.pool.acquire().await?;
    let silent = match store::standing(&mut reads, member_id, to.0, to.1).await? {
        // A clearer photo is what it waits for.
        None
        | Some(Standing {
            waits_for: Some(WaitReason::Unconfirmed),
            ..
        }) => None,
        Some(standing) if standing.silent => Some(standing.claim_id),
        Some(standing) => return Ok(standing.claim_id),
    };
    if !document::store::theirs(&mut reads, member_id, &papers(claim)).await? {
        return Err(Reason::PaperNotTheirs.into());
    }
    let in_office = places::of_member(&mut reads, member_id, None, false)
        .await?
        .iter()
        .any(|place| place.organization.kind == Kind::Brokerage);
    drop(reads);
    if in_office {
        return refused(state, member_id, to, RefusalReason::InOtherKind, &[]).await;
    }
    let vault = state.vault.as_ref();
    match name_is(&state.pool, vault, member_id, written.name).await? {
        NameIs::Theirs => {}
        // The 대표 an agent names is another person; staff check the papers.
        NameIs::Another | NameIs::Unknown if claim.delegated.is_some() => {}
        NameIs::Another => {
            return refused(state, member_id, to, RefusalReason::NameDiffers, &[]).await
        }
        NameIs::Unknown => return Err(Reason::NotVerified.into()),
    }
    let registry = state
        .registry
        .as_deref()
        .ok_or_else(|| Problem::unavailable(anyhow!("the tax office cannot be asked")))?;
    let question = Question {
        certificate: read(&state.pool, vault, member_id, claim.certificate_id).await?,
        written,
        delegated: claim.delegated.is_some(),
        floor: state.queries.certificate_confidence_floor,
    };
    let answer = question.put(registry, Some(ANSWER_WITHIN)).await;
    if let Some(error) = answer.as_ref().err().filter(|error| error.is::<NotTaken>()) {
        tracing::warn!(%error, "a business claim cannot be asked of");
        return Err(Reason::ValuesInvalid.into());
    }
    if let Some(before) = claim.instead_of.filter(|before| Some(*before) != silent) {
        put_right(state, member_id, before).await?;
    }
    match answer {
        Ok(Ok(said)) => keep(state, (silent, member_id), claim, &question, Some(said)).await,
        Ok(Err((reason, differs))) => match silent {
            Some(claim_id) => {
                let mut tx = state.pool.begin().await?;
                places::hold(&mut tx, member_id).await?;
                store::refuse_silent(&mut tx, (claim_id, member_id), reason, &differs).await?;
                commit(tx).await?;
                Ok(claim_id)
            }
            None => refused(state, member_id, to, reason, &differs).await,
        },
        Err(error) => {
            tracing::warn!(
                error = format!("{error:#}"),
                "a business claim is kept: the tax office did not answer"
            );
            keep(state, (silent, member_id), claim, &question, None).await
        }
    }
}

/// Takes back the claim `before`, which its member now writes under another number, unless the tax office answered for it.
async fn put_right(state: &AppState, member_id: MemberId, before: ClaimId) -> Answer<()> {
    let mut tx = state.pool.begin().await?;
    places::hold(&mut tx, member_id).await?;
    let silent = store::one(&mut tx, before)
        .await?
        .is_some_and(|claim| claim.member_id == member_id && claim.ask_again_at.is_some());
    if silent {
        let (why, by) = (RefusalReason::Withdrawn, By::Member(member_id));
        store::refuse_and_forget(&mut tx, before, why, &[], by).await?;
    }
    commit_so_far(tx).await?;
    Ok(())
}

/// Keeps a claim for its address to be placed: what the tax office `said` of it under the 대표's name, or as it is written
/// for it to be asked again, over the claim `silent` when that one is put right.
async fn keep(
    state: &AppState,
    (silent, member_id): (Option<ClaimId>, MemberId),
    claim: &NewBusinessClaim,
    question: &Question<'_>,
    said: Option<(Said, String)>,
) -> Answer<ClaimId> {
    let claim_id = silent.unwrap_or_else(ClaimId::now_v7);
    let name = said
        .as_ref()
        .map_or(question.written.name, |(_, name)| name);
    let sealed = state
        .vault
        .seal(member_id, NAME, claim_id.as_uuid(), name)
        .await?;
    let keeps = question.keeps(said.as_ref().map(|(said, _)| said), &sealed);
    let papers = Papers {
        certificate_id: claim.certificate_id,
        power_of_attorney_id: claim.delegated.as_ref().map(|by| by.power_of_attorney_id),
        seal_certificate_id: claim.delegated.as_ref().map(|by| by.seal_certificate_id),
    };
    let mut tx = state.pool.begin().await?;
    places::hold(&mut tx, member_id).await?;
    if silent.is_some() {
        // Decided meanwhile, it stays as it was decided.
        store::write_anew(&mut tx, claim_id, member_id, &keeps, papers).await?;
        commit(tx).await?;
        return Ok(claim_id);
    }
    let number = question.written.number;
    match store::standing(&mut tx, member_id, Kind::Business, number).await? {
        None => {}
        // This one takes the place of the claim whose photo did not read.
        Some(Standing {
            claim_id: unread,
            waits_for: Some(WaitReason::Unconfirmed),
            ..
        }) => {
            let over = Move::Refuse(RefusalReason::CertificateUnreadable);
            let by = By::Member(member_id);
            store::decide(&mut tx, unread, over, &Basis::default(), by).await?;
        }
        // Another of theirs, sent beside this one to another copy of the service.
        Some(standing) => return Ok(standing.claim_id),
    }
    store::check(&mut tx, claim_id, member_id, &keeps, papers).await?;
    commit(tx).await?;
    Ok(claim_id)
}

impl Decider {
    /// Asks the tax office again of `claim`, which it did not answer for, and leaves it as an answer at once would have:
    /// kept, to be decided as the others are, or refused, its member told. Whether it was refused.
    ///
    /// # Errors
    /// It does not answer, or the vault or the store fails.
    pub(super) async fn ask_again(
        &self,
        registry: &dyn BusinessRegistry,
        claim: &Row,
    ) -> anyhow::Result<bool> {
        let vault = self.vault.as_ref();
        let (claim_id, member_id) = (claim.claim_id, claim.member_id);
        let sealed = claim
            .representative_name
            .as_ref()
            .context("a claim to ask of keeps its name")?;
        let name = vault
            .open(member_id, NAME, claim_id.as_uuid(), sealed)
            .await?;
        let question = Question {
            certificate: read(&self.pool, vault, member_id, claim.certificate_id).await?,
            written: Written::kept(claim, &name).context("a claim to ask of keeps its values")?,
            delegated: claim.power_of_attorney_id.is_some(),
            floor: self.queries.certificate_confidence_floor,
        };
        let answer = match question.put(registry, None).await {
            // Asked for ever it would say the same: a person looks at what its member wrote.
            Err(error) if error.is::<NotTaken>() => {
                tracing::warn!(%claim_id, error = format!("{error:#}"), "a kept claim cannot be asked of");
                Err((RefusalReason::Other, Vec::new()))
            }
            answer => answer?,
        };
        let sealed = match &answer {
            Ok((_, name)) => {
                vault
                    .seal(member_id, NAME, claim_id.as_uuid(), name)
                    .await?
            }
            Err(_) => Vec::new(),
        };
        let mut tx = self.pool.begin().await?;
        places::hold(&mut tx, member_id).await?;
        // Decided, taken back or written otherwise while it was asked: this answer is of nothing any more.
        if !store::still_asked(&mut tx, claim).await? {
            return Ok(false);
        }
        let refused = match answer {
            Ok((said, _)) => {
                let papers = Papers {
                    certificate_id: claim.certificate_id,
                    power_of_attorney_id: claim.power_of_attorney_id,
                    seal_certificate_id: claim.seal_certificate_id,
                };
                let keeps = question.keeps(Some(&said), &sealed);
                store::write_anew(&mut tx, claim_id, member_id, &keeps, papers).await?;
                false
            }
            Err((reason, differs)) => {
                let who = (claim_id, member_id);
                store::refuse_silent(&mut tx, who, reason, &differs).await?;
                store::tell_decided(&mut tx, who, Move::Refuse(reason), "nts").await?;
                true
            }
        };
        commit(tx).await?;
        Ok(refused)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use foundation_shared_kernel::DocumentId;
    use serde_json::json;
    use uuid::Uuid;

    use super::{papers, NewBusinessClaim};
    use crate::claim::{rules, Claimant};

    #[test]
    fn a_claim_names_the_papers_its_claimant_is_told_of() {
        let id = DocumentId::new(Uuid::nil());
        for (claimant, delegated) in [
            (Claimant::BusinessRepresentative, None),
            (
                Claimant::BusinessAgent,
                Some(json!({ "power_of_attorney_id": id, "seal_certificate_id": id })),
            ),
        ] {
            for certificate in [None, Some(id)] {
                let claim: NewBusinessClaim = serde_json::from_value(json!({
                    "registration_number": "9999900001",
                    "opened_on": "2020-01-01",
                    "representative_name": "합성 대표",
                    "trade_name": "합성 공장",
                    "address": "합성시 합성로 1",
                    "certificate_id": certificate,
                    "delegated": delegated,
                }))
                .expect("a claim");
                let named: Vec<_> = papers(&claim).into_iter().map(|(_, kind)| kind).collect();
                let told: Vec<_> = rules::papers(claimant)
                    .iter()
                    .filter(|paper| paper.required || certificate.is_some())
                    .map(|paper| paper.kind)
                    .collect();
                assert_eq!(named, told, "{claimant:?}");
            }
        }
    }
}
