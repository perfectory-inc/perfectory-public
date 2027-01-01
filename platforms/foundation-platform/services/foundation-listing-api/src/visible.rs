//! Whether a listing is seen now, and by whom: the one statement of it, in SQL, which every read of the public's runs.
//!
//! A listing is out while it is published, its office or business is open and its lister answers for it. Nothing is written
//! when an office stops: the next read asks the member service's own view. Every fragment names the row of `listing.listing` as `l`.

use sqlx::{Postgres, QueryBuilder};
use uuid::Uuid;

/// Whether the listing's lister may have a listing out, never null. One of no office or business (imported before anyone said
/// whose it is) is its owner's, while they are a member who may act; no new one is ever out so (`rules::may_be_public`).
macro_rules! listed_by_someone {
    () => {
        "(CASE WHEN l.organization_id IS NOT NULL THEN \
             (SELECT true FROM member.organization_open o WHERE o.organization_id = l.organization_id) \
           ELSE l.owner_member_id IS NULL OR \
             (SELECT true FROM member.acting_member a WHERE a.member_id = l.owner_member_id) END) IS TRUE"
    };
}

macro_rules! out {
    () => {
        concat!(
            "l.publication = 'published' AND ",
            listed_by_someone!(),
            // One whose contract is over is its owner's again once the daily run gives it back, and until then no one's to
            // be sold through the brokerage.
            " AND (l.contract_ends_on IS NULL OR l.contract_ends_on >= listing.today())",
            // Its lister answered for it in time (`crate::validity`).
            " AND (l.lapses_on IS NULL OR l.lapses_on >= listing.today())"
        )
    };
}

/// Whether the listing's lister may have a listing out.
///
/// Each listing's is asked by its key. An `EXISTS` says the same, and the planner answers it by finding all the
/// organizations that are open first, which a page of fifty waits for as long as the whole country does.
pub const LISTED_BY_SOMEONE: &str = listed_by_someone!();

/// Whether the listing is out.
pub const OUT: &str = out!();

/// Whether anyone at all sees the listing: its photos are open at the edge.
pub const PUBLIC: &str = concat!(out!(), " AND l.visibility = 'public'");

/// Whose eyes an answer is for, by what they see of the listings that are out.
///
/// What is asked for the first two names no one, so an answer made for one member is right for every other.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Eye {
    /// Anyone's: the public ones.
    Anyone,
    /// A representative's of a business: the `verified_business` ones too. A member of an office alone is not one, or a
    /// rival office would read what an owner sells quietly.
    Business,
    /// This member's, who sees what is theirs besides.
    Own(Uuid),
}

/// Adds the columns `business` and `own` that tell whose eyes `member`'s are ([`Eye::of`]).
pub fn eye(member: Uuid, sql: &mut QueryBuilder<'_, Postgres>) {
    sql.push("b.business, EXISTS (SELECT FROM listing.listing l WHERE (l.organization_id = ANY (ARRAY( \
                  SELECT h.organization_id FROM member.membership_current h WHERE h.member_id = ")
        .push_bind(member)
        .push(")) OR l.organization_id IS NULL AND l.owner_member_id = ")
        .push_bind(member)
        .push(") AND l.visibility <> 'public' AND NOT (b.business AND l.visibility = 'verified_business') AND ")
        .push(OUT)
        .push(") AS own FROM (SELECT ");
    of_a_business(member, sql);
    sql.push(" AS business) b");
}

impl Eye {
    /// `member`'s, who is of a `business` or not and has a listing of their `own` out that they would not see otherwise.
    #[must_use]
    pub const fn of(member: Uuid, business: bool, own: bool) -> Self {
        match (business, own) {
            (_, true) => Self::Own(member),
            (true, false) => Self::Business,
            (false, false) => Self::Anyone,
        }
    }
}

/// Whether the listing is out and `eye` sees it.
pub fn to(eye: Eye, sql: &mut QueryBuilder<'_, Postgres>) {
    sql.push(OUT);
    match eye {
        Eye::Anyone => {
            sql.push(" AND l.visibility = 'public'");
        }
        Eye::Business => {
            sql.push(" AND l.visibility IN ('public', 'verified_business')");
        }
        Eye::Own(member) => {
            sql.push(" AND (l.visibility = 'public' OR (l.visibility = 'verified_business' AND ");
            of_a_business(member, sql);
            sql.push(") OR ");
            held_by(member, sql);
            sql.push(")");
        }
    }
}

/// Whether the listing is out for businesses alone and `eye`, which is of none, does not see it: they are told how many
/// such there are, and nothing of any one.
pub fn locked(eye: Eye, sql: &mut QueryBuilder<'_, Postgres>) {
    if eye == Eye::Business {
        sql.push("false");
        return;
    }
    sql.push(OUT)
        .push(" AND l.visibility = 'verified_business'");
    if let Eye::Own(member) = eye {
        sql.push(" AND NOT ");
        of_a_business(member, sql);
        sql.push(" AND (");
        held_by(member, sql);
        sql.push(") IS NOT TRUE");
    }
}

/// Whether `member` represents a business.
fn of_a_business(member: Uuid, sql: &mut QueryBuilder<'_, Postgres>) {
    sql.push(
        "EXISTS (SELECT FROM member.membership_current m WHERE m.kind = 'business' AND m.member_id = ",
    )
    .push_bind(member)
    .push(")");
}

/// Whether the listing is out and `reader` may open it by its number.
///
/// What they see ([`to`]), and what the brokerage's agent sent them for their request for help buying or the other
/// temporary member keeps private (`member.shown_listing`, the member service's), which no list and no map has.
pub fn opened_by(reader: Option<Uuid>, sql: &mut QueryBuilder<'_, Postgres>) {
    let Some(member) = reader else {
        return to(Eye::Anyone, sql);
    };
    sql.push("((");
    to(Eye::Own(member), sql);
    sql.push(") OR (")
        .push(OUT)
        .push(
            " AND EXISTS (SELECT FROM member.shown_listing s WHERE s.listing_id = l.listing_id AND s.member_id = ",
        )
        .push_bind(member)
        .push(")))");
}

/// Whether the listing is `member`'s to see and to change: of an office or a business they are in now, or their own when
/// it is of neither. One who left the office keeps no hold on its listings.
pub fn held_by(member: Uuid, sql: &mut QueryBuilder<'_, Postgres>) {
    sql.push(
        "CASE WHEN l.organization_id IS NOT NULL THEN EXISTS (SELECT FROM member.membership_current h \
         WHERE h.organization_id = l.organization_id AND h.member_id = ",
    )
    .push_bind(member)
    .push(") ELSE l.owner_member_id = ")
    .push_bind(member)
    .push(" END");
}

/// Whether the brokerage has the listing from `member`, who reads what it does with it and changes nothing.
pub fn entrusted_by(member: Uuid, sql: &mut QueryBuilder<'_, Postgres>) {
    sql.push("l.listing_id = ANY (ARRAY(SELECT e.listing_id FROM listing.entrusted_by e WHERE e.member_id = ")
        .push_bind(member)
        .push("))");
}
