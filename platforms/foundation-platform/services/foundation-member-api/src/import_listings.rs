//! The old listings' owners, in the old Gongzzang members' import (one-off: 옛 공짱 회원 이전 완료).
//!
//! The old listings came through the old public API with no person on them. The copy names each one's author and
//! office by id: the author is the member the import made for that id, or merged it into, and the office the one its
//! registration number names here. Nothing is matched by a name or a phone. The database appends the version
//! (`listing.old_listing_gets_its_owner`); this role holds nothing else of a listing. A listing its new owner's or
//! office's standing would hide is left as it is and counted by why. One of a member the import left out of the business
//! its number names here is theirs alone: that business is others'.

use std::collections::{BTreeMap, BTreeSet};

use catalog_domain::real_estate_broker::number_key;
use foundation_shared_kernel::{ListingId, MemberId, OrganizationId};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    import::{business_digits, LeftOut, OldMember},
    organization::store::of_workplace,
};

/// Who an old listing was written by and for, by the old ids.
pub struct OldListing {
    /// The listing's id, the same here.
    pub listing_id: ListingId,
    /// The old user who wrote it.
    pub author: Option<Uuid>,
    /// The old user who managed it: compared with the author, never moved.
    pub manager: Option<Uuid>,
    /// Whether it names an office.
    pub office: bool,
    /// Its broker office's registration number.
    pub registration_no: Option<String>,
    /// Its business office's registration number.
    pub business_no: Option<String>,
}

/// What the run made of the old listings the store holds.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Owners {
    /// Listings given their owner this run.
    pub linked: u64,
    /// Of them, those given their office or business too.
    pub with_office: u64,
    /// Of them, those whose office no member here is of: given their owner alone.
    pub office_not_here: u64,
    /// Listings left as they were, by why.
    pub not_linked: BTreeMap<String, u64>,
    /// Listings of the store whose old manager is another user than their author.
    pub other_manager: u64,
    /// Listings of the store whose author was left out of a business that is others', whatever became of the listing.
    pub company_of_another: u64,
    /// Their authors.
    pub company_of_another_authors: u64,
}

type OldListingRow = (
    ListingId,
    Option<Uuid>,
    Option<Uuid>,
    bool,
    Option<String>,
    Option<String>,
);

/// The old listings.
///
/// # Errors
/// The copy cannot be read.
pub async fn read_listings(source: &PgPool) -> sqlx::Result<Vec<OldListing>> {
    let rows: Vec<OldListingRow> = sqlx::query_as(
        "SELECT p.id, p.author_user_id, p.manager_user_id, p.office_id IS NOT NULL, \
                o.broker_registration_number, b.business_registration_number \
         FROM gz_core.sale_property p \
         LEFT JOIN gz_core.broker_office o ON o.id = p.office_id \
         LEFT JOIN gz_core.business_office b ON b.id = p.office_id \
         ORDER BY p.id",
    )
    .fetch_all(source)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(listing_id, author, manager, office, registration_no, business_no)| OldListing {
                listing_id,
                author,
                manager,
                office,
                registration_no,
                business_no,
            },
        )
        .collect())
}

/// Gives each of `listings` the store holds with no owner the member and office its old ids name.
///
/// Run after the members and their offices. A second run finds them owned.
///
/// # Errors
/// The store cannot be read or written.
pub async fn import_listings(
    pool: &PgPool,
    members: &[OldMember],
    left_out: &LeftOut,
    listings: &[OldListing],
) -> anyhow::Result<Owners> {
    let accounts: BTreeMap<Uuid, MemberId> =
        sqlx::query_as("SELECT gongzzang_user_id, member_id FROM member.gongzzang_import")
            .fetch_all(pool)
            .await?
            .into_iter()
            .collect();
    let inactive: BTreeSet<Uuid> = members
        .iter()
        .filter(|member| !member.active)
        .map(|member| member.user_id)
        .collect();
    let offices: Vec<(OrganizationId, String)> =
        sqlx::query_as("SELECT organization_id, registration_number FROM member.organization WHERE kind = 'brokerage'")
            .fetch_all(pool)
            .await?;
    let mut owners = Owners::default();
    let mut left_out_authors = BTreeSet::new();
    for old in listings {
        let member = old.author.and_then(|author| accounts.get(&author).copied());
        let brokerage = brokerage(&offices, old.registration_no.as_deref());
        let not_theirs = member.and_then(|member| left_out.get(&member));
        let business = match old.business_no.as_deref().and_then(business_digits) {
            Some(number) if !not_theirs.is_some_and(|numbers| numbers.contains(&number)) => {
                of_workplace(&mut *pool.acquire().await?, &number).await?
            }
            _ => None,
        };
        let stopped = member.is_some() && stopped(pool, brokerage, business).await?;
        // Asked with no member, the store still says whether it holds the listing, and appends nothing.
        let answer: String =
            sqlx::query_scalar("SELECT listing.old_listing_gets_its_owner($1, $2, $3, $4)")
                .bind(old.listing_id)
                .bind(member.filter(|_| !stopped))
                .bind(brokerage)
                .bind(business)
                .fetch_one(pool)
                .await?;
        if answer != "not_held" && old.manager.is_some() && old.manager != old.author {
            owners.other_manager += 1;
        }
        if answer != "not_held" && not_theirs.is_some() {
            owners.company_of_another += 1;
            left_out_authors.extend(member);
        }
        let why = match answer.as_str() {
            "linked" => {
                owners.linked += 1;
                if brokerage.or(business).is_some() {
                    owners.with_office += 1;
                } else if old.office {
                    owners.office_not_here += 1;
                }
                continue;
            }
            "no_member" if stopped => "office_stopped",
            "no_member" => match old.author {
                None => "no_author",
                Some(author) if inactive.contains(&author) => "author_not_active",
                Some(_) => "author_not_a_member",
            },
            other => other,
        };
        *owners.not_linked.entry(why.to_owned()).or_default() += 1;
    }
    owners.company_of_another_authors = left_out_authors.len() as u64;
    Ok(owners)
}

/// The one office here of `registration_no`, or `None` when none or more than one is.
fn brokerage(
    offices: &[(OrganizationId, String)],
    registration_no: Option<&str>,
) -> Option<OrganizationId> {
    let key = registration_no.and_then(number_key)?;
    let mut found = offices
        .iter()
        .filter(|(_, held)| number_key(held).as_ref() == Some(&key));
    let (id, _) = found.next()?;
    found.next().is_none().then_some(*id)
}

/// Whether this office or business may not list now: a listing of one is shown to no one.
async fn stopped(
    pool: &PgPool,
    brokerage: Option<OrganizationId>,
    business: Option<OrganizationId>,
) -> sqlx::Result<bool> {
    let lists_as: Vec<OrganizationId> = brokerage.into_iter().chain(business).collect();
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM unnest($1::uuid[]) AS lists (organization_id) \
             WHERE NOT EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = lists.organization_id))",
    )
    .bind(lists_as)
    .fetch_one(pool)
    .await
}
