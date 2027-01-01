//! What was read of a paper beside what we know, worked out each time staff look: the tax office's word and a person's
//! verification may come after the paper.

use chrono::{DateTime, Months, NaiveDate, Utc};
use foundation_shared_kernel::{ClaimId, DocumentId, ListingId, MemberId};
use sqlx::PgPool;
use uuid::Uuid;

use super::{
    http::{Compared, ComparedWith, ComparisonResult, FieldRead, StaffDocumentRow, UnknownWhy},
    store, Field, Kind,
};
use crate::{
    claim::{self, rules::SEAL_ISSUED_WITHIN_MONTHS, store::Row as Claim},
    identity::{compact, name_is, NameIs},
    place,
    vault::Vault,
};

/// How long before its upload a seal certificate may be issued.
const ISSUED_WITHIN: Months = Months::new(SEAL_ISSUED_WITHIN_MONTHS);

/// A comparison's result, and why it is not known.
type Outcome = (ComparisonResult, Option<UnknownWhy>);

const fn is(same: bool) -> Outcome {
    if same {
        (ComparisonResult::Same, None)
    } else {
        (ComparisonResult::Different, None)
    }
}

const fn unknown(why: UnknownWhy) -> Outcome {
    (ComparisonResult::Unknown, Some(why))
}

/// A listing a paper is for: where it is, and the claim by which its business's 대표 joined.
struct Listing {
    id: ListingId,
    place_id: Option<String>,
    by_business: bool,
    /// Its business's 법인등록번호, when the tax office confirmed one.
    corporation: Option<String>,
    claim: Option<Claim>,
}

/// A business the tax office confirmed, and the 대표 it did so by.
struct Confirmed {
    claim: Claim,
    representative: Option<String>,
}

/// Where a paper's address is, as the lane placed it.
#[derive(sqlx::FromRow)]
struct Place {
    placed_at: Option<DateTime<Utc>>,
    place_id: Option<String>,
}

/// Everything a paper is compared with.
struct Known {
    /// The claims it was handed in for.
    claims: Vec<Confirmed>,
    /// The listings it is for, each with the business that lists it.
    listings: Vec<(Listing, Option<Confirmed>)>,
    place: Option<Place>,
}

async fn confirmed(vault: &dyn Vault, claim: Claim) -> anyhow::Result<Confirmed> {
    let representative = match &claim.representative_name {
        Some(sealed) => Some(
            vault
                .open(
                    claim.member_id,
                    claim::store::NAME,
                    claim.claim_id.as_uuid(),
                    sealed,
                )
                .await?,
        ),
        None => None,
    };
    Ok(Confirmed {
        claim,
        representative,
    })
}

/// A listing as it is, and the claim by which its business's 대표 joined.
#[derive(sqlx::FromRow)]
struct Listed {
    listing_id: ListingId,
    place_id: Option<String>,
    by_business: bool,
    corporation: Option<String>,
    claim_id: Option<ClaimId>,
}

/// The listings `ids` as they are now.
async fn listings(pool: &PgPool, ids: &[ListingId]) -> sqlx::Result<Vec<Listing>> {
    let place = place::now("l.place_id");
    let rows: Vec<Listed> = sqlx::query_as(&format!(
        "SELECT l.listing_id, {place} AS place_id, l.organization_kind IS NOT DISTINCT FROM 'business' AS by_business, \
                (SELECT o.corporate_registration_number FROM member.organization o \
                  WHERE o.organization_id = l.organization_id) AS corporation, \
                (SELECT c.claim_id FROM member.claim c WHERE l.organization_kind = 'business' \
                 AND c.organization_id = l.organization_id AND c.state = 'joined' \
                 ORDER BY c.recorded_at DESC LIMIT 1) AS claim_id \
         FROM listing.listing_of l WHERE l.listing_id = ANY ($1) ORDER BY l.listing_id"
    ))
    .bind(ids)
    .fetch_all(pool)
    .await?;
    let mut listings = Vec::with_capacity(rows.len());
    for listed in rows {
        let claim = match listed.claim_id {
            Some(claim_id) => {
                let mut reads = pool.acquire().await?;
                claim::store::one(&mut reads, claim_id).await?
            }
            None => None,
        };
        listings.push(Listing {
            id: listed.listing_id,
            place_id: listed.place_id,
            by_business: listed.by_business,
            corporation: listed.corporation,
            claim,
        });
    }
    Ok(listings)
}

async fn known(
    pool: &PgPool,
    vault: &dyn Vault,
    paper: &StaffDocumentRow,
    only: Option<ListingId>,
) -> anyhow::Result<Known> {
    let mut claims = Vec::new();
    // Seen from a listing, a paper is compared with that listing alone.
    let claim_ids: &[ClaimId] = if only.is_some() {
        &[]
    } else {
        &paper.claim_ids
    };
    for claim_id in claim_ids {
        let mut reads = pool.acquire().await?;
        let claim = claim::store::one(&mut reads, *claim_id).await?;
        drop(reads);
        // One refused at once keeps nothing the tax office said.
        if let Some(claim) = claim.filter(|claim| claim.opened_on.is_some()) {
            claims.push(confirmed(vault, claim).await?);
        }
    }
    let listing_ids = only.map_or_else(|| paper.listing_ids.clone(), |id| vec![id]);
    let mut listed = Vec::new();
    for mut listing in listings(pool, &listing_ids).await? {
        let lists = match listing.claim.take() {
            Some(claim) => Some(confirmed(vault, claim).await?),
            None => None,
        };
        listed.push((listing, lists));
    }
    let place = place::now("r.place_id");
    let place = sqlx::query_as(&format!(
        "SELECT placed_at, {place} AS place_id FROM member.document_reading r \
         WHERE document_id = $1 AND address IS NOT NULL ORDER BY recorded_at DESC, reading_id DESC LIMIT 1"
    ))
    .bind(paper.document_id)
    .fetch_optional(pool)
    .await?;
    Ok(Known {
        claims,
        listings: listed,
        place,
    })
}

impl Known {
    /// The address read, beside each listing's place.
    fn placed(&self) -> Vec<Compared> {
        self.listings
            .iter()
            .map(|(listing, _)| {
                let found = match (&self.place, &listing.place_id) {
                    (
                        Some(Place {
                            placed_at: None, ..
                        }),
                        _,
                    ) => unknown(UnknownWhy::BeingPlaced),
                    (None | Some(Place { place_id: None, .. }), _) => {
                        unknown(UnknownWhy::NotPlaced)
                    }
                    (Some(_), None) => unknown(UnknownWhy::ListingNotPlaced),
                    (Some(read), Some(listed)) => is(read.place_id.as_ref() == Some(listed)),
                };
                compared(
                    ComparedWith::ListingPlace,
                    Some(listing.id.as_uuid()),
                    found,
                )
            })
            .collect()
    }

    /// `number`, a corporation's on a title deed, beside that of each business the paper is for.
    fn incorporated(&self, number: &str) -> Vec<Compared> {
        let with = |id, corporation: Option<&str>| {
            let found = corporation.map_or_else(
                || unknown(UnknownWhy::NotConfirmed),
                |own| is(own == number),
            );
            compared(ComparedWith::Representative, Some(id), found)
        };
        let claims = self.claims.iter().map(|business| {
            with(
                business.claim.claim_id.as_uuid(),
                business.claim.corporation(),
            )
        });
        let listings = self
            .listings
            .iter()
            .filter(|(listing, _)| listing.by_business)
            .map(|(listing, _)| with(listing.id.as_uuid(), listing.corporation.as_deref()));
        claims.chain(listings).collect()
    }

    /// What `same` says of each business the paper is for: that of its claims, and that which lists its listings.
    fn represented(&self, same: impl Fn(&Confirmed) -> Option<bool>) -> Vec<Compared> {
        let with = |id, business: Option<&Confirmed>| {
            let found = business
                .and_then(&same)
                .map_or_else(|| unknown(UnknownWhy::NotConfirmed), is);
            compared(ComparedWith::Representative, Some(id), found)
        };
        let claims = self
            .claims
            .iter()
            .map(|business| with(business.claim.claim_id.as_uuid(), Some(business)));
        let listings = self
            .listings
            .iter()
            .filter(|(listing, _)| listing.by_business)
            .map(|(listing, business)| with(listing.id.as_uuid(), business.as_ref()));
        claims.chain(listings).collect()
    }

    /// `text`, read as `field` of a certificate, beside what the tax office confirmed of each claim.
    fn claimed(&self, field: Field, text: &str) -> Vec<Compared> {
        self.claims
            .iter()
            .filter_map(|Confirmed { claim, .. }| {
                let day = claim.opened_on.map(|day| day.to_string());
                let said = match field {
                    Field::RegistrationNumber => Some(&claim.registration_number),
                    Field::TradeName => claim.trade_name.as_ref(),
                    Field::OpenedOn => day.as_ref(),
                    Field::Address => claim.address.as_ref(),
                    Field::Sector => claim.sector.as_ref(),
                    Field::Item => claim.item.as_ref(),
                    Field::CorporateRegistrationNumber => {
                        claim.corporate_registration_number.as_ref()
                    }
                    _ => None,
                }?;
                let same = compact(said) == compact(text);
                // A claim names one 업태 and one 종목 of the several a certificate may.
                if !same && matches!(field, Field::Sector | Field::Item) {
                    return None;
                }
                Some(compared(
                    ComparedWith::Claim,
                    Some(claim.claim_id.as_uuid()),
                    is(same),
                ))
            })
            .collect()
    }
}

const fn compared(with: ComparedWith, id: Option<Uuid>, (result, why): Outcome) -> Compared {
    Compared {
        with,
        id,
        result,
        why,
    }
}

/// `name` beside the one the verification of `member_id`, who uploaded the paper, gave.
async fn lister(
    pool: &PgPool,
    vault: &dyn Vault,
    member_id: MemberId,
    name: &str,
) -> anyhow::Result<Compared> {
    let found = match name_is(pool, vault, member_id, name).await? {
        NameIs::Theirs => is(true),
        NameIs::Another => is(false),
        NameIs::Unknown => unknown(UnknownWhy::NotVerified),
    };
    Ok(compared(ComparedWith::Lister, None, found))
}

/// The `name` of a seal certificate beside who gave the power in the power of attorney handed in with it: for the same
/// claim, or the same listing.
async fn principal(
    pool: &PgPool,
    vault: &dyn Vault,
    paper: &StaffDocumentRow,
    only: Option<ListingId>,
    name: &str,
) -> anyhow::Result<Vec<Compared>> {
    let beside: Vec<(Uuid, Option<DocumentId>)> = sqlx::query_as(
        "SELECT c.claim_id, (SELECT d.document_id FROM member.document d WHERE d.document_id = c.power_of_attorney_id) \
         FROM member.claim c WHERE $3::uuid IS NULL AND c.member_id = $2 AND c.seal_certificate_id = $1 \
         UNION ALL \
         SELECT l.listing_id, (SELECT d.document_id FROM member.listing_document o JOIN member.document d USING (document_id) \
              WHERE o.listing_id = l.listing_id AND d.member_id = $2 AND d.kind = 'power_of_attorney' \
                AND d.stored_at IS NOT NULL ORDER BY d.recorded_at DESC LIMIT 1) \
         FROM member.listing_document l WHERE l.document_id = $1 AND ($3::uuid IS NULL OR l.listing_id = $3)",
    )
    .bind(paper.document_id)
    .bind(paper.member_id)
    .bind(only)
    .fetch_all(pool)
    .await?;
    let mut all = Vec::with_capacity(beside.len());
    for (id, power_of_attorney) in beside {
        let given = match power_of_attorney {
            Some(document_id) => store::values(pool, vault, paper.member_id, document_id).await?,
            None => super::values::Values::default(),
        };
        let found = given.of(Field::Principal).next().map_or_else(
            || unknown(UnknownWhy::NoPowerOfAttorney),
            |principal| is(compact(principal) == compact(name)),
        );
        all.push(compared(ComparedWith::Principal, Some(id), found));
    }
    Ok(all)
}

/// Whether a paper issued on `day` was at most [`ISSUED_WITHIN`] old when it was uploaded, in Seoul.
fn fresh(day: &str, uploaded: DateTime<Utc>) -> Option<bool> {
    let day: NaiveDate = day.parse().ok()?;
    let uploaded = (uploaded + chrono::Duration::hours(9)).date_naive();
    Some(uploaded.checked_sub_months(ISSUED_WITHIN)? <= day && day <= uploaded)
}

/// Puts beside each of `fields`, read of `paper`, what it is compared with; `only` its listing when it is seen from one.
///
/// # Errors
/// The store cannot be read, or the vault cannot open a name.
pub async fn compare(
    pool: &PgPool,
    vault: &dyn Vault,
    paper: &StaffDocumentRow,
    only: Option<ListingId>,
    fields: &mut [FieldRead],
) -> anyhow::Result<()> {
    let known = known(pool, vault, paper, only).await?;
    for read in fields {
        let Some(text) = read.text.as_deref() else {
            continue;
        };
        let representative = |business: &Confirmed| {
            let name = business.representative.as_deref()?;
            Some(compact(name) == compact(text))
        };
        read.compared = match (paper.kind, read.field) {
            (Kind::BusinessCertificate, field) => known.claimed(field, text),
            (Kind::TitleDeed | Kind::PowerOfAttorney, Field::Address) => known.placed(),
            (Kind::TitleDeed, Field::Owner) => {
                let mut all = vec![lister(pool, vault, paper.member_id, text).await?];
                all.extend(known.represented(representative));
                all
            }
            (Kind::TitleDeed, Field::CorporateRegistrationNumber) => known.incorporated(text),
            (Kind::PowerOfAttorney, Field::Agent) => {
                vec![lister(pool, vault, paper.member_id, text).await?]
            }
            (Kind::PowerOfAttorney, Field::Principal) => known.represented(representative),
            (Kind::SealCertificate, Field::Name) => {
                principal(pool, vault, paper, only, text).await?
            }
            (Kind::SealCertificate, Field::IssuedOn) => fresh(text, paper.recorded_at)
                .map(|fresh| compared(ComparedWith::IssuedWithin, None, is(fresh)))
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone as _, Utc};

    use super::fresh;

    #[test]
    fn a_seal_certificate_is_good_for_three_months() {
        let uploaded = Utc.with_ymd_and_hms(2026, 12, 23, 16, 0, 0).single();
        let told = |day| uploaded.and_then(|uploaded| fresh(day, uploaded));
        // It is the 24th in Seoul.
        assert_eq!(told("2026-09-24"), Some(true));
        assert_eq!(told("2026-09-23"), Some(false));
        assert_eq!(told("2026-12-24"), Some(true));
        assert_eq!(told("2026-12-25"), Some(false));
        assert_eq!(told("언젠가"), None);
    }
}
