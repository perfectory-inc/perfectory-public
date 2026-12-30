//! Whether a listing is seen now, and by whom: the one statement of it, in SQL, which every read of the public's runs.
//!
//! A listing is out while it is published, its office or business is open and its lister answers for it. Nothing is written
//! when an office stops: the next read asks the member service's own view. Every fragment names the row of `listing.listing` as `l`.

use sqlx::{Postgres, QueryBuilder};
use uuid::Uuid;

/// Whether the listing's lister may have a listing out. One of no office or business (imported before anyone said whose
/// it is) is its owner's, while they are a member who may act; no new one is ever out so (`rules::may_be_public`).
macro_rules! listed_by_someone {
    ($exists:literal) => {
        listed_by_someone!(
            $exists "(SELECT true FROM member.organization_open o WHERE o.organization_id = l.organization_id)",
            $exists
        )
    };
    ($($open:literal)+, $exists:literal) => {
        concat!(
            "CASE WHEN l.organization_id IS NOT NULL THEN ",
            $($open,)+
            " ELSE l.owner_member_id IS NULL OR ",
            $exists,
            "(SELECT true FROM member.acting_member a WHERE a.member_id = l.owner_member_id) END"
        )
    };
}

/// Whether the listing's lister may have a listing out.
pub const LISTED_BY_SOMEONE: &str = listed_by_someone!("EXISTS ");

/// Whether the brokerage may show the listing still: one whose contract is over is its owner's again once the daily run
/// gives it back, and until then no one's to be sold through it.
macro_rules! under_contract {
    () => {
        " AND (l.contract_ends_on IS NULL OR l.contract_ends_on >= listing.today())"
    };
}

/// Whether its lister answered for it in time (`crate::validity`).
macro_rules! answered_for {
    () => {
        " AND (l.lapses_on IS NULL OR l.lapses_on >= listing.today())"
    };
}

/// Whether the listing is out.
pub const OUT: &str = concat!(
    "l.publication = 'published' AND ",
    listed_by_someone!("EXISTS "),
    under_contract!(),
    answered_for!()
);

/// [`OUT`], asked of one listing after another: for a list that stops at its first ones.
///
/// The planner answers an `EXISTS`
/// by asking which of all the organizations are open first, quicker for a whole map and some 50 ms too many for a page.
pub const OUT_ONE_BY_ONE: &str = concat!(
    "l.publication = 'published' AND ",
    listed_by_someone!(""),
    under_contract!(),
    answered_for!()
);

/// [`OUT`], asked of the many listings of `near`: each of their organizations is asked about once.
///
/// The question defines `near` itself, its listings with their [`SAID`]. With an organization asked about for each of ten
/// thousand listings, nearly all of the time of the country's map went to that, and it took twice as long.
pub const OUT_OF_NEAR: &str = concat!(
    "l.publication = 'published' AND ",
    listed_by_someone!(
        "l.organization_id IN (SELECT o.organization_id FROM member.organization_open o \
         WHERE o.organization_id IN (SELECT near.organization_id FROM near))",
        "EXISTS "
    ),
    under_contract!(),
    answered_for!()
);

/// What whether a listing is seen goes by, of the listing's own.
pub const SAID: &str = "l.publication, l.visibility, l.organization_id, l.owner_member_id, \
    l.contract_ends_on, l.lapses_on";

/// Whether anyone at all sees the listing: its photos are open at the edge.
pub const PUBLIC: &str = concat!(
    "l.publication = 'published' AND l.visibility = 'public' AND ",
    listed_by_someone!("EXISTS "),
    under_contract!(),
    answered_for!()
);

/// Whether the listing is out ([`OUT`], [`OUT_ONE_BY_ONE`] or [`OUT_OF_NEAR`]) and `reader` sees it.
///
/// Anyone sees a public one, a representative of a business a `verified_business` one (a member of an office alone is not one: a rival office would read what an owner sells
/// quietly), and its own lister any.
pub fn to(reader: Option<Uuid>, out: &'static str, sql: &mut QueryBuilder<'_, Postgres>) {
    sql.push(out);
    let Some(member) = reader else {
        sql.push(" AND l.visibility = 'public'");
        return;
    };
    sql.push(" AND (l.visibility = 'public' OR (l.visibility = 'verified_business' AND ");
    of_a_business(member, sql);
    sql.push(") OR ");
    held_by(member, sql);
    sql.push(")");
}

/// Whether the listing is out for businesses alone and `reader`, who is of none, does not see it: they are told how many
/// such there are, and nothing of any one.
pub fn locked(reader: Option<Uuid>, sql: &mut QueryBuilder<'_, Postgres>) {
    sql.push(OUT)
        .push(" AND l.visibility = 'verified_business'");
    if let Some(member) = reader {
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
        return to(None, OUT, sql);
    };
    sql.push("((");
    to(reader, OUT, sql);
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
