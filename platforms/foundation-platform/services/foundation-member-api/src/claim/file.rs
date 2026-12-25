//! A member makes a claim: what the tax office says of a business now, and the claim kept as that leaves it. An office's is
//! [`super::office`]'s.
//!
//! No connection is held while it is asked.

use anyhow::anyhow;
use catalog_domain::real_estate_broker::unit_key;
use chrono::NaiveDate;
use service_shell::Problem;
use uuid::Uuid;

use super::{
    compare::{compare, whose, Compared, Whose},
    http::{NewBusinessClaim, NewClaim},
    office,
    store::{self, Basis, Confirmed, Move, Papers, NAME},
    RefusalReason, WaitReason,
};
use crate::{
    document::{self, values::Values, Field},
    identity::{compact, name_is, NameIs},
    membership::store::{self as places, By},
    nts::{Asked, BusinessRegistry, Registered},
    organization::{has_corporate_number, is_corporation, Kind},
    refusal::Reason,
    Answer, AppState,
};

/// Makes the claim `new` of `member_id`: the claim that stands, theirs before or made now.
///
/// # Errors
/// The claim cannot be judged: too many were refused, no name is verified, a value has not its shape, or the roster, the
/// tax office, the vault or the store does not answer.
pub(crate) async fn file(state: &AppState, member_id: Uuid, new: &NewClaim) -> Answer<Uuid> {
    let _answering = state.queries.may_claim(&state.pool, member_id).await??;
    match new {
        NewClaim::Brokerage(claim) => office::claim(state, member_id, claim).await,
        NewClaim::Business(claim) => business(state, member_id, claim).await,
    }
}

/// Keeps a claim refused at once, and the fields that differ when they are why.
pub(super) async fn refused(
    state: &AppState,
    member_id: Uuid,
    to: (Kind, &str),
    reason: RefusalReason,
    differs: &[Field],
) -> Answer<Uuid> {
    let claim_id = Uuid::now_v7();
    let mut tx = state.pool.begin().await?;
    let refused = Move::Refuse(reason);
    store::decided_at_once(&mut tx, claim_id, member_id, to, refused, differs).await?;
    tx.commit().await?;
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
            && written.item.chars().count() <= 100;
        if !shaped {
            return Err(Reason::ValuesInvalid);
        }
        if written.corporate.is_none() && has_corporate_number(written.number) {
            return Err(Reason::CorporateNumberMissing);
        }
        Ok(written)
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
) -> Answer<Result<(Compared, String), RefusalReason>> {
    let first = compare(registry, &written.asked(written.name))
        .await
        .map_err(Problem::unavailable)?;
    if let Some(read) = certificate.filter(|_| unknown(&first)) {
        if read.representatives_missing {
            return Ok(Err(RefusalReason::RepresentativesNotShown));
        }
        for other in beside(read, written.name).into_iter().take(MOST_ASKED) {
            let said = compare(registry, &written.asked(other))
                .await
                .map_err(Problem::unavailable)?;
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

/// The papers `claim` names, each of its kind.
fn papers(claim: &NewBusinessClaim) -> Vec<(Uuid, document::Kind)> {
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

/// A business's 대표, or a company's agent with its papers, claims it by the certificate's values; the claim then waits
/// for its address to be placed ([`super::decide`]).
///
/// The tax office must confirm the number, the opening date and the 대표. The other fields are the certificate's word when
/// the claim comes with one: the photo is compared once it is read.
async fn business(state: &AppState, member_id: Uuid, claim: &NewBusinessClaim) -> Answer<Uuid> {
    let written = Written::of(claim)?;
    let to = (Kind::Business, written.number);
    let mut reads = state.pool.acquire().await?;
    match store::standing(&mut reads, member_id, to.0, to.1).await? {
        // A clearer photo is what it waits for.
        None | Some((_, Some(WaitReason::Unconfirmed))) => {}
        Some((standing, _)) => return Ok(standing),
    }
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
        NameIs::Unknown | NameIs::Unverified => return Err(Reason::NotVerified.into()),
    }
    let registry = state
        .registry
        .as_deref()
        .ok_or_else(|| Problem::unavailable(anyhow!("the tax office cannot be asked")))?;
    let certificate = match claim.certificate_id {
        Some(id) => Some(document::store::values(&state.pool, vault, member_id, id).await?),
        None => None,
    };
    let theirs = certificate.as_ref().filter(|_| claim.delegated.is_none());
    let (compared, name) = match ask(registry, &written, theirs).await? {
        Ok(said) => said,
        Err(reason) => return refused(state, member_id, to, reason, &[]).await,
    };
    let floor = state.queries.certificate_confidence_floor;
    let whose = certificate
        .as_ref()
        .map(|read| whose(read, written.number, floor));
    match judged(compared, &written, whose.as_ref()) {
        Ok(said) => keep(state, member_id, claim, &written, (&said, &name)).await,
        Err((reason, differs)) => {
            // Which fields, never what they say.
            tracing::info!(?reason, ?differs, "a business claim was refused");
            refused(state, member_id, to, reason, &differs).await
        }
    }
}

/// Keeps what the tax office `said` of a claim under the 대표's `name`, for its address to be placed.
async fn keep(
    state: &AppState,
    member_id: Uuid,
    claim: &NewBusinessClaim,
    written: &Written<'_>,
    (said, name): (&Said, &str),
) -> Answer<Uuid> {
    let claim_id = Uuid::now_v7();
    let name = state.vault.seal(member_id, NAME, claim_id, name).await?;
    let kept = |text: &'_ str| (said.kinds && !text.is_empty()).then(|| text.to_owned());
    let (sector, item) = (kept(written.sector), kept(written.item));
    let unit = unit_key(&said.address);
    let confirmed = Confirmed {
        opened_on: written.opened_on,
        trade_name: &said.trade_name,
        address: &said.address,
        address_unit: unit.as_deref(),
        sector: sector.as_deref(),
        item: item.as_deref(),
        corporate_registration_number: written.corporate.as_deref(),
        representative_name: &name,
        unconfirmed: &said.unconfirmed,
    };
    let papers = Papers {
        certificate_id: claim.certificate_id,
        power_of_attorney_id: claim.delegated.as_ref().map(|by| by.power_of_attorney_id),
        seal_certificate_id: claim.delegated.as_ref().map(|by| by.seal_certificate_id),
    };
    let mut tx = state.pool.begin().await?;
    places::hold(&mut tx, member_id).await?;
    match store::standing(&mut tx, member_id, Kind::Business, written.number).await? {
        None => {}
        // This one takes the place of the claim whose photo did not read.
        Some((unread, Some(WaitReason::Unconfirmed))) => {
            let over = Move::Refuse(RefusalReason::CertificateUnreadable);
            let by = By::Member(member_id);
            store::decide(&mut tx, unread, over, &Basis::default(), by).await?;
        }
        // Another of theirs, sent beside this one to another copy of the service.
        Some((standing, _)) => return Ok(standing),
    }
    store::check(
        &mut tx,
        claim_id,
        member_id,
        written.number,
        &confirmed,
        papers,
    )
    .await?;
    tx.commit().await?;
    Ok(claim_id)
}
