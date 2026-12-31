//! The store of places: the one door into `member.membership_version`, whose newest version is `member.membership`. It
//! tells a member of each change of theirs that another made.

use chrono::{DateTime, Utc};
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use super::{
    roster,
    rules::{self, Ground, JoinRefusal},
    Duty, EndedReason, Role, VerifiedThrough,
};
use crate::{
    audit,
    organization::{store::COLUMNS, Kind, Organization, Standing},
};

/// Who writes a version of a place.
#[derive(Clone, Copy, Debug)]
pub enum By<'a> {
    /// The service itself: a check that runs every day.
    Service,
    /// A member.
    Member(Uuid),
    /// Staff, with their note.
    Staff {
        /// Who.
        id: &'a str,
        /// What they checked.
        note: &'a str,
    },
}

impl<'a> By<'a> {
    fn actor(self) -> String {
        match self {
            Self::Service => "system:member-service".to_owned(),
            Self::Member(member_id) => format!("member:{member_id}"),
            Self::Staff { id, .. } => format!("staff:{id}"),
        }
    }

    const fn columns(self) -> (Option<Uuid>, Option<&'a str>, Option<&'a str>) {
        match self {
            Self::Service => (None, None, None),
            Self::Member(member_id) => (Some(member_id), None, None),
            Self::Staff { id, note } => (None, Some(id), Some(note)),
        }
    }
}

/// A place a member is to have.
#[derive(Clone, Copy, Debug)]
pub struct NewPlace<'a> {
    /// Where.
    pub organization_id: Uuid,
    /// Whose.
    pub member_id: Uuid,
    /// As what.
    pub role: Role,
    /// On what proof.
    pub verified_through: VerifiedThrough,
    /// The roster's row of them, when it proved them.
    pub roster_person_id: Option<i64>,
    /// The claim they join by.
    pub claim_id: Option<Uuid>,
    /// Who puts them there.
    pub by: By<'a>,
}

/// What became of a place, as its member is told (contract `Notification.detail.place`); none when they made the change
/// themself, or are told of it as another thing: a claim's decision, or the representative who came for them.
fn told(change: Change, by: By<'_>, member_id: Uuid) -> Option<&'static str> {
    match (change, by) {
        (_, By::Member(by)) if by == member_id => None,
        (
            Change::Listed(_)
            | Change::End(EndedReason::Resigned | EndedReason::Replaced | EndedReason::MemberLeft),
            _,
        ) => None,
        (Change::Role(_), _) => Some("role_set"),
        (Change::End(EndedReason::OrganizationClosed), _) => Some("closed"),
        (Change::End(EndedReason::Removed), By::Member(_)) => Some("removed_by_representative"),
        (Change::End(EndedReason::Removed), By::Staff { .. }) => Some("removed_by_staff"),
        // The day's check removes the one kind: a broker's office in as another business.
        (Change::End(EndedReason::Removed), By::Service) => Some("broker_office"),
    }
}

/// Tells `member_id` what became of their place in `organization_id`, with their role in it when that is the news.
async fn tell(
    tx: &mut PgConnection,
    organization_id: Uuid,
    member_id: Uuid,
    became: &str,
    role: Option<Role>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
         SELECT $1, $2, 'membership_changed', kind, organization_id::text, \
                jsonb_strip_nulls(jsonb_build_object('place', $4::text, 'role', $5::text)) \
         FROM member.organization WHERE organization_id = $3",
    )
    .bind(Uuid::now_v7())
    .bind(member_id)
    .bind(organization_id)
    .bind(became)
    .bind(role)
    .execute(&mut *tx)
    .await
    .map(|_| ())
}

/// Holds `member_id`'s places and papers still until the transaction ends: one member's change one at a time.
///
/// # Errors
/// The store does not answer.
pub async fn hold(tx: &mut PgConnection, member_id: Uuid) -> sqlx::Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
        .bind(member_id)
        .execute(&mut *tx)
        .await
        .map(|_| ())
}

/// Holds the business `named` still until the transaction ends: who represents it, and which numbers are its.
///
/// `named` is a 사업자등록번호, a 법인등록번호 or an organization's id. One decision on it at a time. Taken in that order and
/// before any member of it is held ([`hold`]), always, so no two wait for each other.
///
/// # Errors
/// The store does not answer.
pub async fn hold_business(tx: &mut PgConnection, named: &str) -> sqlx::Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('business:' || $1::text, 0))")
        .bind(named)
        .execute(&mut *tx)
        .await
        .map(|_| ())
}

/// The role `member_id` has in `organization_id` now, none when they are not in it.
///
/// # Errors
/// The store cannot be read.
pub async fn role(
    reads: &mut PgConnection,
    organization_id: Uuid,
    member_id: Uuid,
) -> sqlx::Result<Option<Role>> {
    sqlx::query_scalar(
        "SELECT role FROM member.membership WHERE organization_id = $1 AND member_id = $2 AND active",
    )
    .bind(organization_id)
    .bind(member_id)
    .fetch_optional(&mut *reads)
    .await
}

/// What `member_id` may do in `organization_id` now, none when they are not in it.
///
/// # Errors
/// The store cannot be read.
pub async fn duties(
    reads: &mut PgConnection,
    organization_id: Uuid,
    member_id: Uuid,
) -> sqlx::Result<Option<Vec<Duty>>> {
    sqlx::query_scalar(
        "SELECT member.duties(kind, role) FROM member.membership \
         WHERE organization_id = $1 AND member_id = $2 AND active",
    )
    .bind(organization_id)
    .bind(member_id)
    .fetch_optional(&mut *reads)
    .await
}

/// Each role `organization_id` has, by its kind, with what one of it may do there.
///
/// # Errors
/// The store cannot be read.
pub async fn roles(
    reads: &mut PgConnection,
    organization_id: Uuid,
) -> sqlx::Result<Vec<(Role, Vec<Duty>)>> {
    sqlx::query_as(
        "SELECT r.role, d.can FROM member.organization o \
         CROSS JOIN unnest(ARRAY['representative', 'broker', 'assistant']) WITH ORDINALITY r (role, nth) \
         CROSS JOIN LATERAL (SELECT member.duties(o.kind, r.role) AS can) d \
         WHERE o.organization_id = $1 AND cardinality(d.can) > 0 ORDER BY r.nth",
    )
    .bind(organization_id)
    .fetch_all(&mut *reads)
    .await
}

/// Puts a member in an organization, or says why not. One who is there in that role already, or who comes by an invite and
/// is there in any, stays as they are.
///
/// # Errors
/// The store cannot be read or written.
pub async fn join(
    tx: &mut PgConnection,
    place: &NewPlace<'_>,
) -> sqlx::Result<Result<(), JoinRefusal>> {
    hold(tx, place.member_id).await?;
    let acting: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM member.acting_member WHERE member_id = $1)")
            .bind(place.member_id)
            .fetch_one(&mut *tx)
            .await?;
    let held: Vec<Kind> = sqlx::query_scalar(
        "SELECT DISTINCT kind FROM member.membership WHERE member_id = $1 AND active",
    )
    .bind(place.member_id)
    .fetch_all(&mut *tx)
    .await?;
    let organization: (Kind, Standing) = sqlx::query_as(
        "SELECT kind, standing FROM member.organization_standing WHERE organization_id = $1",
    )
    .bind(place.organization_id)
    .fetch_one(&mut *tx)
    .await?;
    let ground = match place.verified_through {
        VerifiedThrough::Staff => Ground::Staff,
        VerifiedThrough::Roster
        | VerifiedThrough::Nts
        | VerifiedThrough::Invite
        | VerifiedThrough::Import => Ground::Proven,
    };
    if let Err(refusal) = rules::join(acting, &held, organization, ground) {
        return Ok(Err(refusal));
    }
    let now = role(tx, place.organization_id, place.member_id).await?;
    if now == Some(place.role)
        || (now.is_some() && place.verified_through == VerifiedThrough::Invite)
    {
        return Ok(Ok(()));
    }
    let (by_member_id, by_staff_id, note) = place.by.columns();
    let version: i32 = sqlx::query_scalar(
        "INSERT INTO member.membership_version (organization_id, member_id, version, role, active, verified_through, \
                roster_person_id, claim_id, by_member_id, by_staff_id, note) \
         SELECT $1, $2, coalesce(max(version), 0) + 1, $3, true, $4, $5, $6, $7, $8, $9 \
         FROM member.membership_version WHERE organization_id = $1 AND member_id = $2 RETURNING version",
    )
    .bind(place.organization_id)
    .bind(place.member_id)
    .bind(place.role)
    .bind(place.verified_through)
    .bind(place.roster_person_id)
    .bind(place.claim_id)
    .bind(by_member_id)
    .bind(by_staff_id)
    .bind(note)
    .fetch_one(&mut *tx)
    .await?;
    audit(
        tx,
        "membership.join",
        &place.by.actor(),
        &place.member_id.to_string(),
        &json!({
            "organization_id": place.organization_id, "version": version, "role": place.role,
            "verified_through": place.verified_through, "claim_id": place.claim_id,
        }),
    )
    .await?;
    // A claim's own decision tells of the place it gives.
    if place.claim_id.is_none() && matches!(place.by, By::Staff { .. }) {
        let role = Some(place.role);
        tell(tx, place.organization_id, place.member_id, "joined", role).await?;
    }
    Ok(Ok(()))
}

/// What a place becomes that is there already.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    /// Another role.
    Role(Role),
    /// Its end.
    End(EndedReason),
    /// The roster's row of them, which it did not have before.
    Listed(i64),
}

/// Changes the place `member_id` has in `organization_id` now, keeping what they joined on. Whether they had one that this
/// changes.
///
/// # Errors
/// The store cannot be written.
pub async fn change(
    tx: &mut PgConnection,
    organization_id: Uuid,
    member_id: Uuid,
    change: Change,
    by: By<'_>,
) -> sqlx::Result<bool> {
    hold(tx, member_id).await?;
    let (role, ended_reason, roster_person_id) = match change {
        Change::Role(role) => (Some(role), None, None),
        Change::End(reason) => (None, Some(reason), None),
        Change::Listed(row) => (None, None, Some(row)),
    };
    let (by_member_id, by_staff_id, note) = by.columns();
    let version: Option<i32> = sqlx::query_scalar(
        "INSERT INTO member.membership_version (organization_id, member_id, version, role, active, ended_reason, \
                verified_through, roster_person_id, claim_id, by_member_id, by_staff_id, note) \
         SELECT v.organization_id, v.member_id, v.version + 1, coalesce($3, v.role), $4::text IS NULL, $4, \
                v.verified_through, coalesce(v.roster_person_id, $8), v.claim_id, $5, $6, $7 \
         FROM member.membership m JOIN member.membership_version v USING (organization_id, member_id, version) \
         WHERE m.organization_id = $1 AND m.member_id = $2 AND m.active AND ($3::text IS NULL OR m.role <> $3) \
           AND ($8::bigint IS NULL OR v.roster_person_id IS NULL) \
         RETURNING version",
    )
    .bind(organization_id)
    .bind(member_id)
    .bind(role)
    .bind(ended_reason)
    .bind(by_member_id)
    .bind(by_staff_id)
    .bind(note)
    .bind(roster_person_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(version) = version else {
        return Ok(false);
    };
    let (action, after) = match change {
        Change::Role(role) => (
            "membership.role_set",
            json!({ "organization_id": organization_id, "version": version, "role": role }),
        ),
        Change::End(reason) => (
            "membership.end",
            json!({ "organization_id": organization_id, "version": version, "ended_reason": reason }),
        ),
        Change::Listed(row) => (
            "membership.listed",
            json!({ "organization_id": organization_id, "version": version, "roster_person_id": row }),
        ),
    };
    audit(tx, action, &by.actor(), &member_id.to_string(), &after).await?;
    if let Some(became) = told(change, by, member_id) {
        tell(tx, organization_id, member_id, became, role).await?;
    }
    Ok(true)
}

/// A place with its organization, as the store answers it.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Place {
    /// Whose.
    pub member_id: Uuid,
    /// The organization.
    #[sqlx(flatten)]
    pub organization: Organization,
    /// The role.
    pub role: Role,
    /// What it may do there.
    pub can: Vec<Duty>,
    /// Whether the member is in it now.
    pub active: bool,
    /// On what proof they joined.
    pub verified_through: VerifiedThrough,
    /// When they last came in.
    pub joined_at: DateTime<Utc>,
    /// When it ended.
    pub ended_at: Option<DateTime<Utc>>,
    /// Why it ended.
    pub ended_reason: Option<EndedReason>,
}

/// `member_id`'s places, those of now first and the newest first: the ended ones too when `ended`, and the one in
/// `organization_id` alone when it is given.
///
/// # Errors
/// The store cannot be read.
pub async fn of_member(
    reads: &mut PgConnection,
    member_id: Uuid,
    organization_id: Option<Uuid>,
    ended: bool,
) -> sqlx::Result<Vec<Place>> {
    sqlx::query_as(&format!(
        "SELECT m.member_id, {COLUMNS}, m.role, member.duties(m.kind, m.role) AS can, m.active, m.verified_through, m.joined_at, CASE WHEN NOT m.active THEN v.recorded_at END AS ended_at, \
                v.ended_reason \
         FROM member.membership m JOIN member.membership_version v USING (organization_id, member_id, version) \
         JOIN member.organization_standing s USING (organization_id) \
         WHERE m.member_id = $1 AND ($2::uuid IS NULL OR m.organization_id = $2) AND (m.active OR $3) \
         ORDER BY m.active DESC, m.joined_at DESC, m.organization_id"
    ))
    .bind(member_id)
    .bind(organization_id)
    .bind(ended)
    .fetch_all(&mut *reads)
    .await
}

/// A person of an organization with their contact's name and email, sealed.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Person {
    /// Who.
    pub member_id: Uuid,
    /// As what.
    pub role: Role,
    /// What that may do there.
    pub can: Vec<Duty>,
    /// Since when.
    pub joined_at: DateTime<Utc>,
    /// Their contact, which both are sealed for.
    pub contact_id: Uuid,
    /// The name their identity verification gave; none when none did.
    pub name: Option<Vec<u8>>,
    /// The email.
    pub email: Option<Vec<u8>>,
    /// Whether the roster holds them at the office now.
    pub listed: bool,
    /// The 종별 it has them as.
    pub member_kind_name: Option<String>,
    /// The 직위 it has them as.
    pub position_name: Option<String>,
}

/// Who is in `organization_id` now, its representatives first: `member_id` alone when it is given.
///
/// # Errors
/// The store cannot be read.
pub async fn people(
    reads: &mut PgConnection,
    organization_id: Uuid,
    member_id: Option<Uuid>,
) -> sqlx::Result<Vec<Person>> {
    sqlx::query_as(&format!(
        "SELECT m.member_id, m.role, member.duties(m.kind, m.role) AS can, m.joined_at, c.contact_id, c.email, \
                listed.id IS NOT NULL AS listed, listed.member_kind_name, listed.position_name, \
                CASE WHEN EXISTS (SELECT FROM member.identity_record r WHERE r.member_id = m.member_id) \
                     THEN c.name END AS name \
         FROM member.membership m \
         JOIN member.membership_version v USING (organization_id, member_id, version) \
         JOIN member.member w ON w.member_id = m.member_id AND w.left_at IS NULL \
         JOIN member.contact c ON c.contact_id = w.contact_id \
         LEFT JOIN LATERAL ({}) listed ON true \
         WHERE m.organization_id = $1 AND m.active AND ($2::uuid IS NULL OR m.member_id = $2) \
         ORDER BY m.role <> 'representative', m.joined_at, m.member_id",
        roster::NOW
    ))
    .bind(organization_id)
    .bind(member_id)
    .fetch_all(&mut *reads)
    .await
}

/// The representatives of `organization_id` who may act now, who came first, first.
///
/// # Errors
/// The store cannot be read.
pub async fn representatives(
    reads: &mut PgConnection,
    organization_id: Uuid,
) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar(
        "SELECT m.member_id FROM member.membership m JOIN member.acting_member a USING (member_id) \
         WHERE m.organization_id = $1 AND m.active AND m.role = 'representative' \
         ORDER BY m.joined_at, m.member_id",
    )
    .bind(organization_id)
    .fetch_all(&mut *reads)
    .await
}
