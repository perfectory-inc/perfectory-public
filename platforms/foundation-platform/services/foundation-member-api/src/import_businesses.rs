//! The old Gongzzang's businesses, in its members' import (one-off: 옛 공짱 회원 이전 완료).
//!
//! Their certificates are read first ([`crate::import_documents`]): two numbers the tax office confirms are one
//! corporation's make one business, which cannot be done once listings are theirs.

use anyhow::Context as _;
use foundation_shared_kernel::{DocumentId, MemberId, OrganizationId};
use serde_json::json;
use service_shell::commit;
use sqlx::{PgConnection, PgPool};

use crate::{
    document::{self, values::Values, Field},
    identity::compact,
    import::{audit, business_digits, put_in, OldBusiness},
    import_documents::ImportedReading,
    membership::{store as places, Role},
    nts::{Asked, BusinessRegistry, BusinessStatus, Registered},
    organization::{self, is_corporation, is_head_office},
    vault::Vault,
};

/// Why who is in no business of others' was not put in this one.
pub(crate) const COMPANY_OF_ANOTHER: &str = "business:company_of_another";

/// What an old business is checked with.
#[derive(Clone, Copy)]
pub struct Checks<'a> {
    /// The tax office, asked how a number stands.
    pub standing: &'a dyn BusinessStatus,
    /// The tax office, asked whether a certificate's values are its record's.
    pub registry: &'a dyn BusinessRegistry,
    /// Opens what was read of the certificates.
    pub vault: &'a dyn Vault,
}

/// What a certificate and the tax office say of an old business.
#[derive(Default)]
struct Proof {
    /// The member is its 대표 by the tax office's record, and it is open or suspended.
    verified: bool,
    /// The 법인등록번호 the tax office confirmed.
    corporation: Option<String>,
}

/// Puts `member_id` in `old`, whose 대표 `verified` is, when the tax office holds it open, or says why not.
///
/// The membership is the tax office's when their certificate bears it out, else the import's; what the certificates came
/// to is counted in `certificates`.
///
/// # Errors
/// The store cannot be read or written, or the vault cannot open a reading.
pub(crate) async fn business_office(
    pool: &PgPool,
    checks: Checks<'_>,
    member_id: MemberId,
    (old, verified): (&OldBusiness, &str),
    certificates: &mut ImportedReading,
) -> anyhow::Result<Result<(), &'static str>> {
    let Some(business_no) = old.business_no.as_deref().and_then(business_digits) else {
        return Ok(Err("business:invalid_number"));
    };
    let held: Option<(OrganizationId, bool)> = sqlx::query_as(
        "SELECT m.organization_id, m.verified_through = 'import' FROM member.membership_current m \
         JOIN member.workplace w USING (organization_id) WHERE m.member_id = $1 AND w.registration_number = $2",
    )
    .bind(member_id)
    .bind(&business_no)
    .fetch_optional(pool)
    .await?;
    let mut moved = false;
    if held.is_none() {
        match checks.standing.status(&business_no).await {
            // A merged number's business goes on: the standing run asks its member for the head office's.
            Ok(Registered::Merged) => moved = true,
            Ok(Registered::Open) => {}
            Ok(Registered::Suspended) => return Ok(Err("business:suspended")),
            Ok(Registered::Closed) => return Ok(Err("business:closed")),
            Ok(Registered::NoMatch) => return Ok(Err("business:unregistered")),
            Err(error) => {
                tracing::warn!(%error, "the tax office could not be asked of an old business");
                return Ok(Err("business:tax_office_unavailable"));
            }
        }
    }
    if let Some((_, false)) = held {
        return Ok(Err("business:already_held"));
    }
    let whose = (member_id, business_no.as_str(), verified);
    let proof = match proof(pool, checks, whose, certificates).await? {
        Ok(proof) => proof,
        // Without it a second business of one corporation could be made: the next run asks again.
        Err(why) => return Ok(Err(why)),
    };
    let mut tx = pool.begin().await?;
    let placed = match held {
        Some((organization_id, _)) => Ok((organization_id, Err("business:already_held"))),
        None => put(
            &mut tx,
            member_id,
            (&business_no, moved),
            proof.corporation.as_deref(),
        )
        .await?
        .map(|organization_id| (organization_id, Ok(()))),
    };
    let (organization_id, put) = match placed {
        Ok(placed) => placed,
        Err(why) => return Ok(Err(why)),
    };
    if proof.verified {
        match raise(&mut tx, member_id, organization_id).await? {
            Raised::Now => certificates.verified += 1,
            Raised::Before => {}
            Raised::Not => certificates.not("represented_by_another"),
        }
    }
    commit(tx).await?;
    Ok(put)
}

/// Puts `member_id` in the business `business_no` is a workplace of, made when there is none: which, or why not.
///
/// Another workplace of the corporation `corporation` joins the business that is it already, of a member who is in it. Who
/// is not joins people already there by the same number alone, and by a branch's or one `moved` to its head office's
/// only while no other number is the head office's: else they claim as anyone does, and are asked of.
async fn put(
    tx: &mut PgConnection,
    member_id: MemberId,
    (business_no, moved): (&str, bool),
    corporation: Option<&str>,
) -> anyhow::Result<Result<OrganizationId, &'static str>> {
    places::hold_business(tx, business_no).await?;
    let mut company = organization::store::of_workplace(tx, business_no).await?;
    let new_here = company.is_none();
    if let Some(corporation) = corporation {
        places::hold_business(tx, corporation).await?;
        if company.is_none() {
            company = organization::store::of_corporation(tx, corporation).await?;
        }
    }
    if let Some(organization_id) = company {
        let people: Vec<MemberId> = sqlx::query_scalar(
            "SELECT member_id FROM member.membership_current WHERE organization_id = $1",
        )
        .bind(organization_id)
        .fetch_all(&mut *tx)
        .await?;
        let theirs = people.contains(&member_id);
        let branch = is_corporation(business_no) && !is_head_office(business_no);
        if !(theirs || people.is_empty())
            && (new_here
                || (branch || moved) && other_head_office(tx, organization_id, business_no).await?)
        {
            return Ok(Err(COMPANY_OF_ANOTHER));
        }
        organization::store::add_workplace(tx, organization_id, business_no).await?;
        if theirs {
            return Ok(Ok(organization_id));
        }
    }
    let organization_id = match company {
        Some(organization_id) => organization_id,
        None => organization::store::business(tx, business_no).await?,
    };
    if let Some(corporation) = corporation {
        organization::store::incorporate(tx, organization_id, corporation).await?;
    }
    let role = Role::Representative;
    if !put_in(tx, member_id, organization_id, role, None).await? {
        return Ok(Err("business:already_held"));
    }
    Ok(Ok(organization_id))
}

/// Whether a head office is among the workplaces of `organization_id` other than `business_no`.
async fn other_head_office(
    tx: &mut PgConnection,
    organization_id: OrganizationId,
    business_no: &str,
) -> sqlx::Result<bool> {
    let numbers: Vec<String> = sqlx::query_scalar(
        "SELECT registration_number FROM member.workplace WHERE organization_id = $1 AND registration_number <> $2",
    )
    .bind(organization_id)
    .bind(business_no)
    .fetch_all(tx)
    .await?;
    Ok(numbers.iter().any(|number| is_head_office(number)))
}

/// What the member's certificates of `business_no` and the tax office say, the newest that bears the business out; or why
/// the business is left to the next run.
async fn proof(
    pool: &PgPool,
    checks: Checks<'_>,
    (member_id, business_no, verified): (MemberId, &str, &str),
    certificates: &mut ImportedReading,
) -> anyhow::Result<Result<Proof, &'static str>> {
    let documents: Vec<DocumentId> = sqlx::query_scalar(
        "SELECT document_id FROM member.document WHERE member_id = $1 AND kind = 'business_certificate' \
         ORDER BY recorded_at DESC, document_id DESC",
    )
    .bind(member_id)
    .fetch_all(pool)
    .await?;
    let mut any = false;
    for document_id in documents {
        let read = document::store::values(pool, checks.vault, member_id, document_id).await?;
        if read.of(Field::RegistrationNumber).next() != Some(business_no) {
            continue;
        }
        any = true;
        match says(checks.registry, &read, business_no, verified).await {
            Ok(proof) => {
                if !proof.verified {
                    certificates.not("head_office_number");
                }
                return Ok(Ok(proof));
            }
            Err("tax_office_unavailable") => return Ok(Err("business:tax_office_unavailable")),
            Err(why) => certificates.not(why),
        }
    }
    if !any {
        certificates.not("no_certificate");
    }
    Ok(Ok(Proof::default()))
}

/// What the tax office says of the certificate `read` of `business_no`, asked under the member's own `verified` name,
/// which it must have among its 대표.
async fn says(
    registry: &dyn BusinessRegistry,
    read: &Values,
    business_no: &str,
    verified: &str,
) -> Result<Proof, &'static str> {
    let opened_on = read.of(Field::OpenedOn).next();
    let opened_on = opened_on
        .and_then(|day| day.parse().ok())
        .ok_or("no_opening_date")?;
    let mut names = read.of(Field::Representative).peekable();
    names.peek().ok_or("no_name")?;
    if !names.any(|name| compact(name) == compact(verified)) {
        return Err("not_the_representative");
    }
    let corporation = read
        .of(Field::CorporateRegistrationNumber)
        .next()
        .filter(|_| is_corporation(business_no));
    // With the 법인등록번호 when it was read, else without: one misread is no other business.
    for corporation in corporation.map(Some).into_iter().chain([None]) {
        let asked = Asked {
            business_no,
            start_date: opened_on,
            name: verified,
            trade_name: "",
            address: "",
            sector: "",
            item: "",
            corp_no: corporation.unwrap_or_default(),
        };
        let said = registry
            .validate(&asked)
            .await
            .context("an imported certificate");
        let verified = match said {
            Ok(Registered::NoMatch) => continue,
            Ok(Registered::Closed) => return Err("closed"),
            Ok(Registered::Open | Registered::Suspended) => true,
            Ok(Registered::Merged) => false,
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "the tax office could not be asked"
                );
                return Err("tax_office_unavailable");
            }
        };
        return Ok(Proof {
            verified,
            corporation: corporation.map(str::to_owned),
        });
    }
    Err("tax_office_02")
}

/// What became of a membership the tax office bears out.
enum Raised {
    /// It is the tax office's now.
    Now,
    /// It was already, by another workplace of the business.
    Before,
    /// Another member represents the business by a check of its own: this is no claim to take their place.
    Not,
}

/// Raises `member_id`'s imported membership of `organization_id` to the tax office's, unless another represents it.
async fn raise(
    tx: &mut PgConnection,
    member_id: MemberId,
    organization_id: OrganizationId,
) -> anyhow::Result<Raised> {
    let raised = sqlx::query(
        "INSERT INTO member.membership_version (organization_id, member_id, version, role, active, verified_through) \
         SELECT m.organization_id, m.member_id, m.version + 1, m.role, true, 'nts' FROM member.membership_current m \
         WHERE m.organization_id = $1 AND m.member_id = $2 AND m.verified_through = 'import' \
           AND NOT EXISTS (SELECT FROM member.membership_current o \
               WHERE o.organization_id = $1 AND o.member_id <> $2 AND o.verified_through <> 'import')",
    )
    .bind(organization_id)
    .bind(member_id)
    .execute(&mut *tx)
    .await?;
    if raised.rows_affected() == 0 {
        let imported: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM member.membership_current \
                 WHERE organization_id = $1 AND member_id = $2 AND verified_through = 'import')",
        )
        .bind(organization_id)
        .bind(member_id)
        .fetch_one(&mut *tx)
        .await?;
        return Ok(if imported {
            Raised::Not
        } else {
            Raised::Before
        });
    }
    let after = json!({ "organization_id": organization_id, "verified_through": "nts" });
    audit(tx, member_id, "modify", &after).await?;
    Ok(Raised::Now)
}
