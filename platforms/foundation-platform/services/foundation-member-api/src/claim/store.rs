//! The store of claims: a claim's row says where it stands, and each move is one row of `member.claim_decision`.

use std::collections::BTreeSet;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{types::Json, PgConnection};
use uuid::Uuid;

use super::{attempt, rules, EndReason, RefusalReason, State, StillRepresents, WaitReason};
use crate::{
    audit,
    document::Field,
    membership::store::By,
    organization::{is_corporation, Kind},
    place,
};

/// The column a claim's 대표's name is sealed to.
pub(crate) const NAME: &str = "representative_name";

/// What a claim moves to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Move {
    /// Staff decide.
    Wait(WaitReason),
    /// Staff look again at the one by which the member is in this organization, who stays in it meanwhile.
    Review(Uuid),
    /// The member is in this organization by it.
    Join(Uuid),
    /// Refused.
    Refuse(RefusalReason),
}

/// The text column a word of one of our enums is kept as.
fn word<T: Serialize>(value: T) -> Option<String> {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
}

impl Move {
    const fn state(self) -> State {
        match self {
            Self::Wait(_) | Self::Review(_) => State::Waiting,
            Self::Join(_) => State::Joined,
            Self::Refuse(_) => State::Refused,
        }
    }

    fn reason(self) -> Option<String> {
        match self {
            Self::Wait(reason) => word(reason),
            Self::Review(_) => word(WaitReason::HeadOffice),
            Self::Refuse(reason) => word(reason),
            Self::Join(_) => None,
        }
    }

    const fn organization_id(self) -> Option<Uuid> {
        match self {
            Self::Join(organization_id) | Self::Review(organization_id) => Some(organization_id),
            Self::Wait(_) | Self::Refuse(_) => None,
        }
    }
}

/// What the tax office said of one earlier representative, as a claim's decision keeps it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct Asked {
    /// Who.
    pub member_id: Uuid,
    /// What it said.
    pub still_represents: StillRepresents,
    /// When it was asked; none when it could not be.
    pub asked_at: Option<DateTime<Utc>>,
    /// Why staff ended them, when the tax office had not denied them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_for: Option<EndReason>,
}

/// The roster office a claim's address met, and by what.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Met {
    /// The office's 시군구 code and registration number.
    pub office: Option<(String, String)>,
    /// `trade_name`, `representative` or `sector`.
    pub by: &'static str,
}

/// What a decision was made on.
#[derive(Clone, Debug, Default)]
pub struct Basis<'a> {
    /// The roster office it met.
    pub met: Option<Met>,
    /// The earlier representatives.
    pub representatives: &'a [Asked],
    /// The readings staff saw.
    pub reading_ids: Vec<Uuid>,
}

/// A business claim's values: the tax office confirmed all but `unconfirmed`.
#[derive(Clone, Debug)]
pub struct Confirmed<'a> {
    /// The claimed number.
    pub registration_number: &'a str,
    /// The opening date.
    pub opened_on: NaiveDate,
    /// The trade name.
    pub trade_name: &'a str,
    /// The address.
    pub address: &'a str,
    /// Its 동·층·호.
    pub address_unit: Option<String>,
    /// The 업태, when it confirmed that.
    pub sector: Option<&'a str>,
    /// The 종목, when it confirmed that.
    pub item: Option<&'a str>,
    /// The corporation's number.
    pub corporate_registration_number: Option<&'a str>,
    /// The 대표's name it confirmed, sealed.
    pub representative_name: &'a [u8],
    /// The fields it did not confirm, for which the certificate stands.
    pub unconfirmed: Vec<Field>,
    /// It did not answer: these are the values as the member wrote them, and it is asked again.
    pub silent: bool,
}

/// The papers a claim names.
#[derive(Clone, Copy, Debug, Default)]
pub struct Papers {
    /// The certificate.
    pub certificate_id: Option<Uuid>,
    /// The power of attorney.
    pub power_of_attorney_id: Option<Uuid>,
    /// The seal certificate.
    pub seal_certificate_id: Option<Uuid>,
}

/// Keeps a business claim whose address is yet to be placed.
///
/// # Errors
/// The store cannot be written: the member has one that waits already.
pub async fn check(
    tx: &mut PgConnection,
    claim_id: Uuid,
    member_id: Uuid,
    confirmed: &Confirmed<'_>,
    papers: Papers,
) -> sqlx::Result<()> {
    write(
        tx,
        "INSERT INTO member.claim (claim_id, member_id, kind, registration_number, state, opened_on, trade_name, \
                address, address_unit, sector, item, corporate_registration_number, representative_name, \
                certificate_id, power_of_attorney_id, seal_certificate_id, unconfirmed, ask_again_at) \
         VALUES ($1, $2, 'business', $3, 'checking', $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, \
                 CASE WHEN $16 THEN now() + interval '30 seconds' END)",
        (claim_id, member_id),
        confirmed,
        papers,
    )
    .await?;
    made(tx, claim_id, member_id).await
}

/// Writes a claim the tax office has not answered for anew, as it answered or as its member put it right: it is decided as
/// one just made is. Whether it was still one.
///
/// # Errors
/// The store cannot be written.
pub async fn write_anew(
    tx: &mut PgConnection,
    claim_id: Uuid,
    member_id: Uuid,
    confirmed: &Confirmed<'_>,
    papers: Papers,
) -> sqlx::Result<bool> {
    // Another address is another place, for the lane to find.
    let written = write(
        tx,
        "UPDATE member.claim SET state = 'checking', state_reason = NULL, opened_on = $4, trade_name = $5, \
                address = $6, address_unit = $7, sector = $8, item = $9, corporate_registration_number = $10, \
                representative_name = $11, certificate_id = $12, power_of_attorney_id = $13, \
                seal_certificate_id = $14, unconfirmed = $15, \
                ask_again_at = CASE WHEN $16 THEN now() + interval '30 seconds' END, \
                pnu = CASE WHEN address = $6 THEN pnu END, place_id = CASE WHEN address = $6 THEN place_id END, \
                unresolved_reason = CASE WHEN address = $6 THEN unresolved_reason END, \
                placed_at = CASE WHEN address = $6 THEN placed_at END \
         WHERE claim_id = $1 AND member_id = $2 AND registration_number = $3 AND ask_again_at IS NOT NULL \
           AND state IN ('checking', 'waiting')",
        (claim_id, member_id),
        confirmed,
        papers,
    )
    .await?;
    if written {
        audit(
            tx,
            "claim.written_anew",
            &format!("member:{member_id}"),
            &member_id.to_string(),
            &json!({ "claim_id": claim_id, "answered": !confirmed.silent }),
        )
        .await?;
    }
    Ok(written)
}

/// Runs `sql`, which writes a business claim's values in the order they are bound here. Whether it wrote it.
async fn write(
    tx: &mut PgConnection,
    sql: &'static str,
    (claim_id, member_id): (Uuid, Uuid),
    confirmed: &Confirmed<'_>,
    papers: Papers,
) -> sqlx::Result<bool> {
    let written = sqlx::query(sql)
        .bind(claim_id)
        .bind(member_id)
        .bind(confirmed.registration_number)
        .bind(confirmed.opened_on)
        .bind(confirmed.trade_name)
        .bind(confirmed.address)
        .bind(&confirmed.address_unit)
        .bind(confirmed.sector)
        .bind(confirmed.item)
        .bind(confirmed.corporate_registration_number)
        .bind(confirmed.representative_name)
        .bind(papers.certificate_id)
        .bind(papers.power_of_attorney_id)
        .bind(papers.seal_certificate_id)
        .bind(&confirmed.unconfirmed)
        .bind(confirmed.silent)
        .execute(&mut *tx)
        .await?;
    Ok(written.rows_affected() == 1)
}

/// Keeps a claim to an office the roster does not have, under its 대표's sealed `name`.
///
/// # Errors
/// The store cannot be written: the member has one that waits already.
pub async fn await_roster(
    tx: &mut PgConnection,
    claim_id: Uuid,
    member_id: Uuid,
    registration_number: &str,
    name: &[u8],
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.claim (claim_id, member_id, kind, registration_number, state, representative_name) \
         VALUES ($1, $2, 'brokerage', $3, 'checking', $4)",
    )
    .bind(claim_id)
    .bind(member_id)
    .bind(registration_number)
    .bind(name)
    .execute(&mut *tx)
    .await?;
    made(tx, claim_id, member_id).await
}

async fn made(tx: &mut PgConnection, claim_id: Uuid, member_id: Uuid) -> sqlx::Result<()> {
    audit(
        tx,
        "claim.made",
        &format!("member:{member_id}"),
        &member_id.to_string(),
        &json!({ "claim_id": claim_id }),
    )
    .await
}

/// Keeps a claim decided as it is made: a broker office's that joins, or either kind's that is refused, which keeps
/// nothing the member wrote but the number, and which fields differ (`unconfirmed`).
///
/// # Errors
/// The store cannot be written.
pub async fn decided_at_once(
    tx: &mut PgConnection,
    claim_id: Uuid,
    member_id: Uuid,
    (kind, registration_number): (Kind, &str),
    to: Move,
    unconfirmed: &[Field],
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.claim (claim_id, member_id, kind, registration_number, state, state_reason, organization_id, \
                unconfirmed) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(claim_id)
    .bind(member_id)
    .bind(kind)
    .bind(registration_number)
    .bind(to.state())
    .bind(to.reason())
    .bind(to.organization_id())
    .bind(unconfirmed)
    .execute(&mut *tx)
    .await?;
    step(tx, claim_id, member_id, to, &Basis::default(), By::Service).await?;
    if let Move::Refuse(reason) = to {
        attempt::count(tx, member_id, &word(reason).unwrap_or_default()).await?;
    }
    Ok(())
}

/// Moves a claim, when it may go there from where it is now. The caller holds its member
/// ([`crate::membership::store::hold`]).
///
/// # Errors
/// The store cannot be read or written.
pub async fn decide(
    tx: &mut PgConnection,
    claim_id: Uuid,
    to: Move,
    basis: &Basis<'_>,
    by: By<'_>,
) -> sqlx::Result<bool> {
    let now: Option<(Uuid, State)> =
        sqlx::query_as("SELECT member_id, state FROM member.claim WHERE claim_id = $1")
            .bind(claim_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((member_id, from)) = now else {
        return Ok(false);
    };
    let may = match to {
        // The one move a joined claim has.
        Move::Review(_) => from == State::Joined,
        Move::Wait(_) | Move::Join(_) | Move::Refuse(_) => rules::may_become(from, to.state()),
    };
    if !may {
        return Ok(false);
    }
    sqlx::query(
        // Refused before the tax office answered, it says so still: other papers may make it wait again.
        "UPDATE member.claim SET state = $2, state_reason = $3, organization_id = $4, \
                ask_again_at = CASE WHEN $2 <> 'joined' THEN ask_again_at END WHERE claim_id = $1",
    )
    .bind(claim_id)
    .bind(to.state())
    .bind(to.reason())
    .bind(to.organization_id())
    .execute(&mut *tx)
    .await?;
    step(tx, claim_id, member_id, to, basis, by).await?;
    Ok(true)
}

/// Refuses a claim the tax office has not answered for, or that its member takes back, and forgets what they wrote but the
/// number, as one refused at once keeps none of it. Whether it could be.
///
/// # Errors
/// The store cannot be read or written.
pub async fn refuse_and_forget(
    tx: &mut PgConnection,
    claim_id: Uuid,
    reason: RefusalReason,
    differs: &[Field],
    by: By<'_>,
) -> sqlx::Result<bool> {
    if !decide(tx, claim_id, Move::Refuse(reason), &Basis::default(), by).await? {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE member.claim SET unconfirmed = $2, opened_on = NULL, trade_name = NULL, address = NULL, \
                address_unit = NULL, sector = NULL, item = NULL, corporate_registration_number = NULL, \
                representative_name = NULL, ask_again_at = NULL WHERE claim_id = $1",
    )
    .bind(claim_id)
    .bind(differs)
    .execute(&mut *tx)
    .await?;
    Ok(true)
}

/// Refuses a claim the tax office had not answered for by its answer, and counts it as one refused at once.
///
/// # Errors
/// The store cannot be read or written.
pub async fn refuse_silent(
    tx: &mut PgConnection,
    (claim_id, member_id): (Uuid, Uuid),
    reason: RefusalReason,
    differs: &[Field],
) -> sqlx::Result<()> {
    if refuse_and_forget(tx, claim_id, reason, differs, By::Service).await? {
        attempt::count(tx, member_id, &word(reason).unwrap_or_default()).await?;
    }
    Ok(())
}

/// Adds what the tax office now says of the earlier representatives to a claim that waits, which stays as it is.
///
/// # Errors
/// The store cannot be read or written.
pub async fn asked_again(
    tx: &mut PgConnection,
    claim_id: Uuid,
    representatives: &[Asked],
    staff_id: &str,
) -> sqlx::Result<bool> {
    let added: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO member.claim_decision (claim_id, step, state, state_reason, office_sigungu_code, \
                office_registration_number, matched_by, representatives) \
         SELECT c.claim_id, d.step + 1, c.state, c.state_reason, d.office_sigungu_code, d.office_registration_number, \
                d.matched_by, $2 \
         FROM member.claim c CROSS JOIN LATERAL (SELECT * FROM member.claim_decision \
              WHERE claim_id = c.claim_id ORDER BY step DESC LIMIT 1) d \
         WHERE c.claim_id = $1 AND c.state = 'waiting' RETURNING (SELECT member_id FROM member.claim WHERE claim_id = $1)",
    )
    .bind(claim_id)
    .bind(Json(representatives))
    .fetch_optional(&mut *tx)
    .await?;
    let Some(member_id) = added else {
        return Ok(false);
    };
    audit(
        tx,
        "claim.asked_again",
        &format!("staff:{staff_id}"),
        &member_id.to_string(),
        &json!({ "claim_id": claim_id }),
    )
    .await?;
    Ok(true)
}

async fn step(
    tx: &mut PgConnection,
    claim_id: Uuid,
    member_id: Uuid,
    to: Move,
    basis: &Basis<'_>,
    by: By<'_>,
) -> sqlx::Result<()> {
    let (staff_id, note, actor) = match by {
        By::Staff { id, note } => (Some(id), Some(note), format!("staff:{id}")),
        By::Member(member_id) => (None, None, format!("member:{member_id}")),
        By::Service => (None, None, "system:member-service".to_owned()),
    };
    let office = basis.met.as_ref().and_then(|met| met.office.as_ref());
    sqlx::query(
        "INSERT INTO member.claim_decision (claim_id, step, state, state_reason, office_sigungu_code, \
                office_registration_number, matched_by, representatives, by_staff_id, note, reading_ids) \
         SELECT $1, coalesce(max(step), 0)::smallint + 1::smallint, $2, $3, $4, $5, $6, $7, $8, $9, $10 \
         FROM member.claim_decision WHERE claim_id = $1",
    )
    .bind(claim_id)
    .bind(to.state())
    .bind(to.reason())
    .bind(office.map(|(sigungu_code, _)| sigungu_code))
    .bind(office.map(|(_, registration_number)| registration_number))
    .bind(basis.met.as_ref().map(|met| met.by))
    .bind(Json(basis.representatives))
    .bind(staff_id)
    .bind(note)
    .bind(&basis.reading_ids)
    .execute(&mut *tx)
    .await?;
    audit(
        tx,
        "claim.decided",
        &actor,
        &member_id.to_string(),
        &json!({
            "claim_id": claim_id, "state": to.state(), "reason": to.reason(),
            "organization_id": to.organization_id(),
        }),
    )
    .await
}

/// A claim as the service works on it.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Row {
    /// The claim.
    pub claim_id: Uuid,
    /// Whose.
    pub member_id: Uuid,
    /// To what.
    pub kind: Kind,
    /// Its registration number.
    pub registration_number: String,
    /// When it was made.
    pub recorded_at: DateTime<Utc>,
    /// Where it stands.
    pub state: State,
    /// What it waits for.
    pub waits_for: Option<WaitReason>,
    /// Why it was refused.
    pub refusal_reason: Option<RefusalReason>,
    /// The opening date.
    pub opened_on: Option<NaiveDate>,
    /// The trade name.
    pub trade_name: Option<String>,
    /// The address.
    pub address: Option<String>,
    /// Its 동·층·호.
    pub address_unit: Option<String>,
    /// The 업태.
    pub sector: Option<String>,
    /// The 종목.
    pub item: Option<String>,
    /// The corporation's number.
    pub corporate_registration_number: Option<String>,
    /// The 대표's name, sealed with the member's key.
    pub representative_name: Option<Vec<u8>>,
    /// The certificate.
    pub certificate_id: Option<Uuid>,
    /// The power of attorney.
    pub power_of_attorney_id: Option<Uuid>,
    /// The seal certificate.
    pub seal_certificate_id: Option<Uuid>,
    /// Where its address is.
    pub place_id: Option<String>,
    /// The lane looked for where its address is.
    pub placed: bool,
    /// The fields the tax office did not confirm.
    pub unconfirmed: Vec<Field>,
    /// Where its member is in by it.
    pub organization_id: Option<Uuid>,
    /// When the tax office is asked of it next; none when it answered.
    pub ask_again_at: Option<DateTime<Utc>>,
}

impl Row {
    /// The 법인등록번호 the tax office confirmed with the claim's other values: what makes two workplaces one business.
    #[must_use]
    pub fn corporation(&self) -> Option<&str> {
        self.corporate_registration_number.as_deref().filter(|_| {
            is_corporation(&self.registration_number)
                && !self
                    .unconfirmed
                    .contains(&Field::CorporateRegistrationNumber)
        })
    }
}

const ROW: &str = "c.claim_id, c.member_id, c.kind, c.registration_number, c.recorded_at, c.state, \
    CASE WHEN c.state = 'waiting' THEN c.state_reason END AS waits_for, \
    CASE WHEN c.state = 'refused' THEN c.state_reason END AS refusal_reason, \
    c.opened_on, c.trade_name, c.address, c.address_unit, c.sector, c.item, c.corporate_registration_number, \
    c.representative_name, c.certificate_id, c.power_of_attorney_id, c.seal_certificate_id, c.place_id, \
    c.placed_at IS NOT NULL AS placed, c.unconfirmed, c.organization_id, c.ask_again_at";

/// The claim `claim_id`, of a member who has not left.
///
/// # Errors
/// The store cannot be read.
pub async fn one(reads: &mut PgConnection, claim_id: Uuid) -> sqlx::Result<Option<Row>> {
    sqlx::query_as(&format!(
        "SELECT {ROW} FROM member.claim c \
         JOIN member.member_current v ON v.member_id = c.member_id AND v.left_at IS NULL WHERE c.claim_id = $1"
    ))
    .bind(claim_id)
    .fetch_optional(&mut *reads)
    .await
}

/// The claim to a business the tax office is to be asked of again now, the longest due first, put off to the next time
/// already: half as long as it has waited, 30 seconds at least and 10 minutes at most.
///
/// # Errors
/// The store cannot be written.
pub async fn to_ask(conn: &mut PgConnection) -> sqlx::Result<Option<Row>> {
    sqlx::query_as(&format!(
        "UPDATE member.claim c SET ask_again_at = now() \
                + least(greatest((now() - c.recorded_at) / 2, interval '30 seconds'), interval '10 minutes') \
         WHERE c.claim_id = (SELECT d.claim_id FROM member.claim d \
              JOIN member.member_current v ON v.member_id = d.member_id AND v.left_at IS NULL \
              WHERE d.ask_again_at <= now() AND d.state IN ('checking', 'waiting') ORDER BY d.ask_again_at LIMIT 1 FOR UPDATE OF d SKIP LOCKED) \
         RETURNING {ROW}"
    ))
    .fetch_optional(&mut *conn)
    .await
}

/// Whether the claim `claim` still waits for the tax office's answer to the values it was asked by.
///
/// # Errors
/// The store cannot be read.
pub async fn still_asked(tx: &mut PgConnection, claim: &Row) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.claim WHERE claim_id = $1 AND ask_again_at = $2 \
                AND state IN ('checking', 'waiting'))",
    )
    .bind(claim.claim_id)
    .bind(claim.ask_again_at)
    .fetch_one(&mut *tx)
    .await
}

/// The claims the tax office has not answered for in a day that are not staff's yet, and whose each is.
///
/// # Errors
/// The store cannot be read.
pub async fn unanswered_for_a_day(reads: &mut PgConnection) -> sqlx::Result<Vec<(Uuid, Uuid)>> {
    sqlx::query_as(
        "SELECT c.claim_id, c.member_id FROM member.claim c \
         JOIN member.member_current v ON v.member_id = c.member_id AND v.left_at IS NULL \
         WHERE c.state = 'checking' AND c.ask_again_at IS NOT NULL AND c.recorded_at < now() - interval '1 day' \
         ORDER BY c.recorded_at LIMIT 100",
    )
    .fetch_all(&mut *reads)
    .await
}

/// Those of `claims` that are not decided and that the lane has not placed.
///
/// # Errors
/// The store cannot be read.
pub async fn not_placed(reads: &mut PgConnection, claims: &[Uuid]) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar(
        "SELECT claim_id FROM member.claim WHERE claim_id = ANY ($1) AND state = 'checking' AND placed_at IS NULL",
    )
    .bind(claims)
    .fetch_all(&mut *reads)
    .await
}

/// The claims to a business the tax office answered for that nobody decided yet, those whose address the lane placed first
/// and then the oldest, without `for_the_lane`: the ones that wait for it.
///
/// One whose certificate stands for what the tax office did not confirm waits until it was read, a day at most
/// (`document::read`).
///
/// # Errors
/// The store cannot be read.
pub async fn undecided(reads: &mut PgConnection, for_the_lane: &[Uuid]) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as(&format!(
        "SELECT {ROW} FROM member.claim c WHERE c.state = 'checking' AND c.kind = 'business' AND c.ask_again_at IS NULL \
           AND (c.placed_at IS NOT NULL OR c.claim_id <> ALL ($1)) \
           AND NOT ((cardinality(c.unconfirmed) > 0 OR num_nonnulls(c.sector, c.item) = 0) AND EXISTS ( \
               SELECT FROM member.document_reading r \
               WHERE r.document_id = c.certificate_id AND r.finished_at IS NULL)) \
         ORDER BY c.placed_at IS NULL, c.recorded_at LIMIT 100"
    ))
    .bind(for_the_lane)
    .fetch_all(&mut *reads)
    .await
}

/// The claims to a business that nobody decided for `minutes`, and whether the lane placed the address of each.
///
/// # Errors
/// The store cannot be read.
pub async fn late(reads: &mut PgConnection, minutes: i32) -> sqlx::Result<BTreeSet<(Uuid, bool)>> {
    let late: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT c.claim_id, c.placed_at IS NOT NULL FROM member.claim c \
         JOIN member.member_current v ON v.member_id = c.member_id AND v.left_at IS NULL \
         WHERE c.state = 'checking' AND c.kind = 'business' \
           AND c.recorded_at < now() - make_interval(mins => $1)",
    )
    .bind(minutes)
    .fetch_all(&mut *reads)
    .await?;
    Ok(late.into_iter().collect())
}

/// The claims to an office that waited for the roster and wait no more, the oldest first: the roster has one of that number
/// now, or `days` are over.
///
/// # Errors
/// The store cannot be read.
pub async fn listed(reads: &mut PgConnection, days: i32) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as(&format!(
        "SELECT {ROW} FROM member.claim c \
         JOIN member.member_current v ON v.member_id = c.member_id AND v.left_at IS NULL \
         WHERE c.state = 'checking' AND c.kind = 'brokerage' \
           AND (c.recorded_at < now() - make_interval(days => $1) OR EXISTS ( \
               SELECT FROM member.real_estate_broker_office o WHERE o.retired_by_load_id IS NULL \
                 AND o.registration_key = regexp_replace(c.registration_number, '[[:space:]-]', '', 'g'))) \
         ORDER BY c.recorded_at LIMIT 100"
    ))
    .bind(days)
    .fetch_all(&mut *reads)
    .await
}

/// Whether the roster has an office of that number, in any 시군구.
///
/// # Errors
/// The store cannot be read.
pub async fn on_roster(reads: &mut PgConnection, registration_number: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.real_estate_broker_office WHERE retired_by_load_id IS NULL \
             AND registration_key = regexp_replace($1, '[[:space:]-]', '', 'g'))",
    )
    .bind(registration_number)
    .fetch_one(&mut *reads)
    .await
}

/// The claims of `member_id` that wait for the roster.
///
/// # Errors
/// The store cannot be read.
pub async fn unlisted_of(reads: &mut PgConnection, member_id: Uuid) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar(
        "SELECT claim_id FROM member.claim WHERE member_id = $1 AND kind = 'brokerage' AND state = 'checking'",
    )
    .bind(member_id)
    .fetch_all(&mut *reads)
    .await
}

/// A claim that still stands.
#[derive(Clone, Copy, Debug, sqlx::FromRow)]
pub struct Standing {
    /// Which.
    pub claim_id: Uuid,
    /// What it waits for.
    pub waits_for: Option<WaitReason>,
    /// The tax office has not answered for it.
    pub silent: bool,
}

/// The claim of `member_id` to that number that still stands: one not decided yet, or the one they are in by.
///
/// # Errors
/// The store cannot be read.
pub async fn standing(
    reads: &mut PgConnection,
    member_id: Uuid,
    kind: Kind,
    registration_number: &str,
) -> sqlx::Result<Option<Standing>> {
    sqlx::query_as(
        "SELECT c.claim_id, CASE WHEN c.state = 'waiting' THEN c.state_reason END AS waits_for, \
                c.ask_again_at IS NOT NULL AS silent FROM member.claim c \
         LEFT JOIN member.membership m ON m.organization_id = c.organization_id AND m.member_id = c.member_id AND m.active \
         WHERE c.member_id = $1 AND c.kind = $2 AND c.registration_number = $3 \
           AND (c.state IN ('checking', 'waiting') OR (c.state = 'joined' AND m.member_id IS NOT NULL)) \
         ORDER BY c.recorded_at DESC LIMIT 1",
    )
    .bind(member_id)
    .bind(kind)
    .bind(registration_number)
    .fetch_optional(&mut *reads)
    .await
}

/// The newest claim by which `member_id` joined `organization_id`.
///
/// # Errors
/// The store cannot be read.
pub async fn joined(
    reads: &mut PgConnection,
    member_id: Uuid,
    organization_id: Uuid,
) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT claim_id FROM member.claim WHERE member_id = $1 AND organization_id = $2 AND state = 'joined' \
         ORDER BY recorded_at DESC LIMIT 1",
    )
    .bind(member_id)
    .bind(organization_id)
    .fetch_optional(&mut *reads)
    .await
}

/// A claim as its member sees it.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Told {
    /// The claim.
    pub claim_id: Uuid,
    /// To what.
    pub kind: Kind,
    /// The office's or the business's name.
    pub name: Option<String>,
    /// Where it stands.
    pub state: State,
    /// What it waits for.
    pub waits_for: Option<WaitReason>,
    /// Why it was refused.
    pub refusal_reason: Option<RefusalReason>,
    /// The fields the tax office did not confirm; none while it has not answered.
    pub unconfirmed: Vec<Field>,
    /// The tax office has not answered for it.
    pub silent: bool,
    /// Where they are in by it.
    pub organization_id: Option<Uuid>,
    /// When it was made.
    pub claimed_at: DateTime<Utc>,
    /// When it was decided.
    pub decided_at: Option<DateTime<Utc>>,
}

/// The twenty newest claims of `member_id` but those they took back, or the one of `claim_id` alone.
///
/// # Errors
/// The store cannot be read.
pub async fn told(
    reads: &mut PgConnection,
    member_id: Uuid,
    claim_id: Option<Uuid>,
) -> sqlx::Result<Vec<Told>> {
    sqlx::query_as(
        "SELECT c.claim_id, c.kind, coalesce(c.trade_name, s.name) AS name, c.state, \
                CASE WHEN c.ask_again_at IS NULL THEN c.unconfirmed ELSE '{}' END AS unconfirmed, \
                c.ask_again_at IS NOT NULL AND c.state <> 'refused' AS silent, \
                CASE WHEN c.state = 'waiting' THEN c.state_reason END AS waits_for, \
                CASE WHEN c.state = 'refused' THEN c.state_reason END AS refusal_reason, \
                CASE WHEN c.state = 'joined' THEN c.organization_id END AS organization_id, \
                c.recorded_at AS claimed_at, \
                CASE WHEN c.state IN ('joined', 'refused') THEN (SELECT max(d.recorded_at) \
                     FROM member.claim_decision d WHERE d.claim_id = c.claim_id) END AS decided_at \
         FROM member.claim c LEFT JOIN member.organization_standing s USING (organization_id) \
         WHERE c.member_id = $1 AND ($2::uuid IS NULL OR c.claim_id = $2) \
           AND NOT (c.state = 'refused' AND c.state_reason = 'withdrawn') \
         ORDER BY c.recorded_at DESC, c.claim_id DESC LIMIT 20",
    )
    .bind(member_id)
    .bind(claim_id)
    .fetch_all(&mut *reads)
    .await
}

/// A representative a claim's organization has now, and what the tax office can be asked about them by.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Earlier {
    /// Who.
    pub member_id: Uuid,
    /// The version of their place, which tells a change since it was read.
    pub version: i32,
    /// Their claim's name, sealed with their key; none of who came without one (the old Gongzzang's, staff's).
    pub claim_id: Option<Uuid>,
    /// The sealed name.
    pub representative_name: Option<Vec<u8>>,
    /// The workplace they claimed.
    pub registration_number: Option<String>,
    /// Its opening date.
    pub opened_on: Option<NaiveDate>,
}

/// Who represents the business `organization_id` now, other than `claimant`, each with the newest claim of theirs that
/// kept a name.
///
/// # Errors
/// The store cannot be read.
pub async fn earlier(
    reads: &mut PgConnection,
    organization_id: Option<Uuid>,
    claimant: Uuid,
) -> sqlx::Result<Vec<Earlier>> {
    sqlx::query_as(
        "SELECT m.member_id, m.version, n.claim_id, n.representative_name, n.registration_number, n.opened_on \
         FROM member.membership_current m \
         LEFT JOIN LATERAL (SELECT e.claim_id, e.representative_name, e.registration_number, e.opened_on \
              FROM member.claim e \
              WHERE e.organization_id = m.organization_id AND e.member_id = m.member_id \
                AND e.representative_name IS NOT NULL ORDER BY e.recorded_at DESC LIMIT 1) n ON true \
         WHERE m.organization_id = $1 AND m.role = 'representative' AND m.member_id <> $2 ORDER BY m.member_id",
    )
    .bind(organization_id)
    .bind(claimant)
    .fetch_all(&mut *reads)
    .await
}

/// The business `claim` is of, as far as the store tells: the one whose workplace its number is, else the corporation the
/// tax office confirmed it is of.
///
/// Else, for one person's business, the one business the claimant has whose every number was closed into its head
/// office's, which the tax office does not name: at worst two businesses of the same person are one. One another person
/// is in too, or which they were let in by a 위임장 for another, is not told to be theirs.
///
/// # Errors
/// The store cannot be read.
pub async fn business(reads: &mut PgConnection, claim: &Row) -> sqlx::Result<Option<Uuid>> {
    if claim.kind != Kind::Business {
        return Ok(None);
    }
    let own = claim.power_of_attorney_id.is_none() && !is_corporation(&claim.registration_number);
    sqlx::query_scalar(
        "SELECT coalesce( \
             (SELECT organization_id FROM member.workplace WHERE registration_number = $1), \
             (SELECT organization_id FROM member.organization WHERE corporate_registration_number = $2), \
             (SELECT (array_agg(m.organization_id))[1] FROM member.membership m \
               WHERE $4 AND m.member_id = $3 AND m.active AND m.kind = 'business' \
                 AND NOT EXISTS (SELECT FROM member.workplace_current w WHERE w.organization_id = m.organization_id \
                       AND (w.standing <> 'merged' OR substr(w.registration_number, 4, 2) BETWEEN '81' AND '88')) \
                 AND NOT EXISTS (SELECT FROM member.membership o WHERE o.organization_id = m.organization_id \
                       AND o.active AND o.member_id <> m.member_id) \
                 AND NOT EXISTS (SELECT FROM member.claim c WHERE c.organization_id = m.organization_id \
                       AND c.member_id = m.member_id AND c.power_of_attorney_id IS NOT NULL) \
              HAVING count(*) = 1))",
    )
    .bind(&claim.registration_number)
    .bind(claim.corporation())
    .bind(claim.member_id)
    .bind(own)
    .fetch_one(&mut *reads)
    .await
}

/// A corporation a member represents whose 법인등록번호 the tax office did not confirm, by their own claim to it.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Unnumbered {
    /// Which.
    pub organization_id: Uuid,
    /// Their claim.
    pub claim_id: Uuid,
    /// The workplace they claimed.
    pub registration_number: String,
    /// Its opening date.
    pub opened_on: NaiveDate,
    /// Its 대표's sealed name.
    pub representative_name: Vec<u8>,
}

/// The corporations without a number that `member_id` represents.
///
/// # Errors
/// The store cannot be read.
pub async fn unnumbered(
    reads: &mut PgConnection,
    member_id: Uuid,
) -> sqlx::Result<Vec<Unnumbered>> {
    sqlx::query_as(
        "SELECT DISTINCT ON (c.organization_id) c.organization_id, c.claim_id, c.registration_number, c.opened_on, \
                c.representative_name \
         FROM member.claim c JOIN member.organization o USING (organization_id) \
         JOIN member.membership m ON m.organization_id = c.organization_id AND m.member_id = c.member_id AND m.active \
         WHERE c.member_id = $1 AND c.kind = 'business' AND o.corporate_registration_number IS NULL \
           AND substr(c.registration_number, 4, 2) BETWEEN '81' AND '88' \
           AND c.opened_on IS NOT NULL AND c.representative_name IS NOT NULL \
         ORDER BY c.organization_id, c.recorded_at DESC",
    )
    .bind(member_id)
    .fetch_all(&mut *reads)
    .await
}

/// The head office of the corporation `organization_id` among its workplaces, and the opening date it was claimed by.
///
/// One that does business comes before one that was closed or merged. No date when nobody claimed it here.
///
/// # Errors
/// The store cannot be read.
pub async fn head_office(
    reads: &mut PgConnection,
    organization_id: Uuid,
) -> sqlx::Result<Option<(String, Option<NaiveDate>)>> {
    sqlx::query_as(
        "SELECT w.registration_number, (SELECT c.opened_on FROM member.claim c \
              WHERE c.organization_id = w.organization_id AND c.registration_number = w.registration_number \
                AND c.opened_on IS NOT NULL ORDER BY c.recorded_at DESC LIMIT 1) AS opened_on \
         FROM member.workplace_current w \
         WHERE w.organization_id = $1 AND substr(w.registration_number, 4, 2) IN ('81', '86', '87', '88') \
         ORDER BY w.standing IN ('open', 'paused') DESC, opened_on NULLS LAST, w.recorded_at LIMIT 1",
    )
    .bind(organization_id)
    .fetch_optional(&mut *reads)
    .await
}

/// A roster office by its 대표's name.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct NamedOffice {
    /// `<시군구>:<등록번호>`.
    pub key: String,
    /// The code of the 시군구 its address is in, or of the one that registered it when its address was not placed.
    pub sigungu_code: String,
    /// Where it is.
    pub place_id: Option<String>,
}

/// The open and closed offices whose 대표 has the name `compact`.
///
/// # Errors
/// The store cannot be read.
pub async fn named_offices(
    reads: &mut PgConnection,
    compact: &str,
) -> sqlx::Result<Vec<NamedOffice>> {
    let office = place::now("o.place_id");
    sqlx::query_as(&format!(
        "SELECT sigungu_code || ':' || registration_no AS key, \
                coalesce(left(pnu, 5), sigungu_code) AS sigungu_code, {office} AS place_id \
         FROM member.real_estate_broker_office o \
         WHERE retired_by_load_id IS NULL AND $1 = ANY (regexp_split_to_array( \
               regexp_replace(coalesce(representative_name, ''), '\\s', '', 'g'), '[,·/]'))"
    ))
    .bind(compact)
    .fetch_all(&mut *reads)
    .await
}

/// Puts other papers in place of those a claim was refused for.
///
/// # Errors
/// The store cannot be written.
pub async fn replace_papers(
    tx: &mut PgConnection,
    claim_id: Uuid,
    power_of_attorney_id: Option<Uuid>,
    seal_certificate_id: Option<Uuid>,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE member.claim SET power_of_attorney_id = coalesce($2, power_of_attorney_id), \
                seal_certificate_id = coalesce($3, seal_certificate_id) WHERE claim_id = $1",
    )
    .bind(claim_id)
    .bind(power_of_attorney_id)
    .bind(seal_certificate_id)
    .execute(&mut *tx)
    .await
    .map(|_| ())
}

/// Tells the member of a claim that it was decided without staff, by what it was; nothing of one that goes to staff.
///
/// # Errors
/// The store cannot be written.
pub async fn tell_decided(
    tx: &mut PgConnection,
    (claim_id, member_id): (Uuid, Uuid),
    to: Move,
    verified_by: &str,
) -> sqlx::Result<()> {
    let kind = match to {
        Move::Join(_) => "business_claim_approved",
        Move::Refuse(_) => "business_claim_refused",
        Move::Wait(_) | Move::Review(_) => return Ok(()),
    };
    let detail = Some(json!({ "verified_by": verified_by }));
    tell(tx, member_id, kind, ("business_claim", claim_id), detail).await
}

/// Tells `member_id` of a claim of theirs or of a business they were in.
///
/// # Errors
/// The store cannot be written.
pub async fn tell(
    tx: &mut PgConnection,
    member_id: Uuid,
    kind: &str,
    (target_kind, target_id): (&str, Uuid),
    detail: Option<serde_json::Value>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::now_v7())
    .bind(member_id)
    .bind(kind)
    .bind(target_kind)
    .bind(target_id.to_string())
    .bind(detail)
    .execute(&mut *tx)
    .await
    .map(|_| ())
}
