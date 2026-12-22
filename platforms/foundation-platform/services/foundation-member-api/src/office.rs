//! A member's place in a broker office. The office's 대표 claims it: their identity verification's name must be the
//! name the roster lists as the 대표 of the office the registration number names. Everyone else joins by the office's
//! invite code, which its representative shows and remakes: the code is their consent. The roster only gives the role
//! a joiner starts with; the representative decides it, and may take anyone out (owner, 2026-12-02). The name is
//! compared, never kept; a member whose claims or codes keep being refused is stopped for the day (`x-member.claims`).

use anyhow::Context as _;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use catalog_domain::real_estate_broker::{BrokerMatch, BrokerVerifyQuery};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::identity::{IdentityError, IdentityVerifier};
use crate::inbox::{no_member, unavailable, unsigned};
use crate::vault::Vault;
use crate::{answer, audit, body, subject, uuid_parameter, AppState, Queries};

/// The body of an office claim (`BrokerageClaim` of the contract). No `Debug`: the token names a person.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerageClaim {
    /// The office's 등록번호.
    pub registration_no: String,
    /// The identity verification's result token.
    pub identity_token: String,
}

/// The body of a join by an invite code (`BrokerageJoin` of the contract). No `Debug`: the token names a person.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerageJoin {
    /// The identity verification's result token.
    pub identity_token: String,
}

/// The body of a representative's change of a member's role (`BrokerageRoleChange` of the contract).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerageRoleChange {
    /// `broker` (소속 공인중개사) or `assistant` (중개보조원).
    pub role: String,
}

/// Why a claim or a join was refused, counted against the member's day.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The registration number is not one the roster could hold.
    Invalid,
    /// The verification agency refused the token.
    IdentityRefused,
    /// The verification names another person than the member's own.
    IdentityMismatch,
    /// The roster lists no one by that name in that office: the sources that answered.
    NoMatch(Vec<&'static str>),
    /// The roster does not hold the office 영업중 (휴업, 업무정지 … or no office row).
    OfficeNotOpen,
    /// The roster lists the person in the office, but not as its 대표: they join by its invite code.
    NotRepresentative,
    /// No office's current invite code is this one.
    UnknownInvite,
    /// The member belongs to a business: an office's people and a business's are never the same (owner 2026-12-02).
    InBusiness,
}

impl Refusal {
    /// The refusal's name, what an answer and a log may say.
    #[must_use]
    pub const fn outcome(&self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::IdentityRefused => "identity_refused",
            Self::IdentityMismatch => "identity_mismatch",
            Self::NoMatch(_) => "no_match",
            Self::OfficeNotOpen => "office_not_open",
            Self::NotRepresentative => "not_representative",
            Self::UnknownInvite => "unknown_invite",
            Self::InBusiness => "in_business",
        }
    }
}

/// What an office claim or join came to.
#[derive(Debug)]
pub enum Claim {
    /// The member holds the place: the membership as it now stands.
    Joined(Value),
    /// The sign-in has no member, or they left.
    NotAMember,
    /// The member has no identity verification on record to compare with.
    NotVerified,
    /// The member's claims were refused too often in the last day.
    TooManyFailures,
    /// The verification agency or the roster could not answer.
    Unavailable,
    /// Refused, and counted.
    Refused(Refusal),
    /// Found only by the live register, which does not give the office's 시군구 (or, to join, its roster row).
    OfficeNotInRoster,
}

impl Claim {
    /// The outcome's name, what a log may say of a claim.
    #[must_use]
    pub const fn outcome(&self) -> &'static str {
        match self {
            Self::Joined(_) => "joined",
            Self::NotAMember => "not_a_member",
            Self::NotVerified => "not_verified",
            Self::TooManyFailures => "too_many_failures",
            Self::Unavailable => "unavailable",
            Self::Refused(refusal) => refusal.outcome(),
            Self::OfficeNotInRoster => "office_not_in_roster",
        }
    }
}

/// What reading an invite code came to.
#[derive(Debug)]
pub enum Invited {
    /// The office the code invites to (`InvitedBrokerage`).
    Office(Value),
    /// The sign-in has no member, or they left.
    NotAMember,
    /// The member's claims were refused too often in the last day.
    TooManyFailures,
    /// No office's current code is this one: counted.
    Unknown,
}

/// What a representative's change of one of their people came to.
#[derive(Debug)]
pub enum Changed {
    /// The member's place as it now stands, in the role set.
    Set(Value),
    /// The member is out of the office.
    Removed,
    /// Not a role a representative gives.
    Invalid,
    /// The caller does not represent the office (or is no member).
    NotRepresentative,
    /// The office has no such member now, other than its representative.
    NoMember,
}

/// An office's person as the store answers them: member, role, since, contact, and the sealed email in base64.
type OfficePerson = (Uuid, String, DateTime<Utc>, Uuid, Option<String>);

/// The roles a representative gives their people.
const STAFF_ROLES: [&str; 2] = ["broker", "assistant"];

/// An email as its owner's office may see it: its first letters and its top-level domain.
fn email_hint(email: &str) -> Option<String> {
    let (local, domain) = email.trim().split_once('@')?;
    let first = |text: &str| text.chars().next();
    let tld = domain.rsplit_once('.').map(|(_, tld)| tld)?;
    Some(format!("{}***@{}***.{tld}", first(local)?, first(domain)?))
}

/// A member's role in an office, from the roster row that found them: an office's 대표 represents it,
/// a 중개보조원 assists, and every other registered person (공인중개사, 중개인) is a broker.
pub fn role(found: &BrokerMatch) -> &'static str {
    if found.position_name.as_deref() == Some("대표") {
        "representative"
    } else if found.member_kind_name.as_deref() == Some("중개보조원") {
        "assistant"
    } else {
        "broker"
    }
}

/// Why the roster row that found a member does not let them hold its office, if it does not: the office is not open.
/// A 중개보조원 holds a place as anyone else does: what they do there is their employer's act (공인중개사법 제15조②),
/// and no listing shows their name (제18조의2).
pub fn ineligible(found: &BrokerMatch) -> Option<Refusal> {
    (found.office_status_name.as_deref() != Some("영업중")).then_some(Refusal::OfficeNotOpen)
}

/// The letters of an invite code: Crockford's base32, no I, L, O or U to misread.
const CODE_LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A new invite code: 40 random bits as eight letters.
fn new_code() -> String {
    let random = Uuid::new_v4();
    // A v4 UUID's first five bytes are all random.
    let bits = random.as_bytes()[..5]
        .iter()
        .fold(0u64, |bits, byte| (bits << 8) | u64::from(*byte));
    (0..8)
        .rev()
        .map(|place| {
            char::from(CODE_LETTERS[usize::try_from((bits >> (place * 5)) & 31).unwrap_or(0)])
        })
        .collect()
}

/// `code` as it is kept, when it can be one: case, spaces and dashes aside, and I, L and O read as 1, 1 and 0.
fn code(typed: &str) -> Option<String> {
    let code: String = typed
        .chars()
        .filter(|letter| !letter.is_whitespace() && *letter != '-')
        .map(|letter| match letter.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            other => other,
        })
        .collect();
    (code.len() == 8 && code.bytes().all(|byte| CODE_LETTERS.contains(&byte))).then_some(code)
}

/// The current version of `member_id`'s place in `brokerage_id`: version, role and active.
async fn current(
    tx: &mut PgConnection,
    brokerage_id: Uuid,
    member_id: Uuid,
) -> sqlx::Result<Option<(i32, String, bool)>> {
    sqlx::query_as(
        "SELECT version, role, active FROM member.brokerage_membership_current \
         WHERE brokerage_id = $1 AND member_id = $2",
    )
    .bind(brokerage_id)
    .bind(member_id)
    .fetch_optional(&mut *tx)
    .await
}

/// Whether `member_id` represents `brokerage_id` now.
async fn represents(
    tx: &mut PgConnection,
    brokerage_id: Uuid,
    member_id: Uuid,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.brokerage_membership_current \
         WHERE brokerage_id = $1 AND member_id = $2 AND active AND role = 'representative')",
    )
    .bind(brokerage_id)
    .bind(member_id)
    .fetch_one(&mut *tx)
    .await
}

impl Queries {
    /// The name the identity verification `token` redeems gives the member `zitadel_sub`, when its CI is the member's
    /// own on record, looked up in the roster under `registration_no`: the row that lists that name there, if any.
    /// Or what the claim came to instead, a refusal counted.
    #[allow(clippy::too_many_arguments)]
    async fn look_up(
        pool: &PgPool,
        broker: &VerifyRealEstateBroker,
        identity: Option<&dyn IdentityVerifier>,
        vault: &dyn Vault,
        member_id: Uuid,
        zitadel_sub: &str,
        registration_no: &str,
        token: &str,
    ) -> anyhow::Result<Result<(Option<BrokerMatch>, Vec<&'static str>), Claim>> {
        let Some(identity) = identity else {
            return Ok(Err(Claim::Unavailable));
        };
        let person = match identity.verify(zitadel_sub, token).await {
            Ok(person) => person,
            Err(IdentityError::Refused) => {
                return refuse(pool, member_id, Refusal::IdentityRefused)
                    .await
                    .map(Err)
            }
            Err(IdentityError::Unavailable(why)) => {
                tracing::warn!(why, "the identity verification agency could not be asked");
                return Ok(Err(Claim::Unavailable));
            }
        };
        let held: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT ci_hmac FROM member.identity_verification WHERE member_id = $1",
        )
        .bind(member_id)
        .fetch_optional(pool)
        .await?;
        let Some(held) = held else {
            return Ok(Err(Claim::NotVerified));
        };
        if vault.identity(&person.ci).await? != held {
            return refuse(pool, member_id, Refusal::IdentityMismatch)
                .await
                .map(Err);
        }
        let Ok(query) = BrokerVerifyQuery::parse(&person.name, None, Some(registration_no)) else {
            return refuse(pool, member_id, Refusal::Invalid).await.map(Err);
        };
        drop(person);
        let Ok(verification) = broker.execute(&query).await else {
            return Ok(Err(Claim::Unavailable));
        };
        let checked = verification
            .checked
            .iter()
            .map(|source| source.as_str())
            .collect();
        Ok(Ok((verification.found, checked)))
    }

    /// The office's 대표 `zitadel_sub` claims the office `registration_no` names, by the identity verification
    /// `token` redeems: the roster must list its name as that office's 대표, the office open. The office is made on
    /// its first claim. Anyone else the roster lists there is refused (`not_representative`): the representative
    /// invites them.
    ///
    /// # Errors
    /// The store cannot be read or written, or the vault cannot make the CI's HMAC.
    #[allow(clippy::too_many_arguments)]
    pub async fn claim(
        &self,
        pool: &PgPool,
        broker: &VerifyRealEstateBroker,
        identity: Option<&dyn IdentityVerifier>,
        vault: &dyn Vault,
        zitadel_sub: &str,
        registration_no: &str,
        token: &str,
    ) -> anyhow::Result<Claim> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(Claim::NotAMember);
        };
        if self.claims_refused_today(pool, member_id).await? {
            return Ok(Claim::TooManyFailures);
        }
        if in_business(pool, member_id).await? {
            return refuse(pool, member_id, Refusal::InBusiness).await;
        }
        let found = match Self::look_up(
            pool,
            broker,
            identity,
            vault,
            member_id,
            zitadel_sub,
            registration_no,
            token,
        )
        .await?
        {
            Ok((Some(found), _)) => found,
            Ok((None, checked)) => return refuse(pool, member_id, Refusal::NoMatch(checked)).await,
            Err(claim) => return Ok(claim),
        };
        if let Some(refusal) = ineligible(&found) {
            return refuse(pool, member_id, refusal).await;
        }
        if role(&found) != "representative" {
            return refuse(pool, member_id, Refusal::NotRepresentative).await;
        }
        let Some(sigungu_code) = found.sigungu_code.as_deref() else {
            return Ok(Claim::OfficeNotInRoster);
        };
        let verified_by = if found.roster_member_id.is_some() {
            "registry"
        } else {
            "vworld_live"
        };
        let mut tx = pool.begin().await?;
        sqlx::query(
            "INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) VALUES ($1, $2, $3) \
             ON CONFLICT (sigungu_code, registration_no) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(sigungu_code)
        .bind(&found.registration_no)
        .execute(&mut *tx)
        .await?;
        let brokerage_id: Uuid = sqlx::query_scalar(
            "SELECT brokerage_id FROM member.brokerage WHERE sigungu_code = $1 AND registration_no = $2",
        )
        .bind(sigungu_code)
        .bind(&found.registration_no)
        .fetch_one(&mut *tx)
        .await?;
        let now = current(&mut tx, brokerage_id, member_id).await?;
        if !now
            .as_ref()
            .is_some_and(|row| row.2 && row.1 == "representative")
        {
            sqlx::query(
                "INSERT INTO member.brokerage_membership_version \
                 (brokerage_id, member_id, version, role, active, verified_by, verified_roster_member_id) \
                 VALUES ($1, $2, $3, 'representative', true, $4, $5)",
            )
            .bind(brokerage_id)
            .bind(member_id)
            .bind(now.as_ref().map_or(1, |row| row.0 + 1))
            .bind(verified_by)
            .bind(found.roster_member_id)
            .execute(&mut *tx)
            .await?;
            audit(
                &mut tx,
                "brokerage.claim",
                &format!("member:{member_id}"),
                &member_id.to_string(),
                &json!({ "brokerage_id": brokerage_id, "role": "representative" }),
            )
            .await?;
        }
        let membership = sqlx::query_scalar(&self.membership)
            .bind(brokerage_id)
            .bind(member_id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Claim::Joined(membership))
    }

    /// The office whose current invite code `typed` is, within its days: its id, 시군구, registration number, and
    /// who made the code.
    async fn invited_office(
        &self,
        pool: &PgPool,
        typed: &str,
    ) -> sqlx::Result<Option<(Uuid, String, String, Uuid)>> {
        let Some(code) = code(typed) else {
            return Ok(None);
        };
        sqlx::query_as(
            "SELECT b.brokerage_id, b.sigungu_code, b.registration_no, i.made_by FROM member.brokerage_invite i \
             JOIN member.brokerage b USING (brokerage_id) \
             WHERE i.code = $1 AND i.recorded_at > now() - make_interval(days => $2) \
             AND i.version = (SELECT max(version) FROM member.brokerage_invite WHERE brokerage_id = i.brokerage_id)",
        )
        .bind(code)
        .bind(self.invite_days)
        .fetch_optional(pool)
        .await
    }

    /// The member `zitadel_sub` joins the office whose current invite code `typed` is: the code is the
    /// representative's consent, so no one approves. The identity verification `token` redeems must be the member's
    /// own; its name, looked up in the roster there, gives the role they start with (a 소속 공인중개사 or 중개보조원
    /// the roster lists; 중개보조원, the least, when it lists none), which the representative may change. One who
    /// holds a place there already keeps it as it is.
    ///
    /// # Errors
    /// The store cannot be read or written, or the vault cannot make the CI's HMAC.
    #[allow(clippy::too_many_arguments)]
    pub async fn join(
        &self,
        pool: &PgPool,
        broker: &VerifyRealEstateBroker,
        identity: Option<&dyn IdentityVerifier>,
        vault: &dyn Vault,
        zitadel_sub: &str,
        typed: &str,
        token: &str,
    ) -> anyhow::Result<Claim> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(Claim::NotAMember);
        };
        if self.claims_refused_today(pool, member_id).await? {
            return Ok(Claim::TooManyFailures);
        }
        if in_business(pool, member_id).await? {
            return refuse(pool, member_id, Refusal::InBusiness).await;
        }
        let Some((brokerage_id, sigungu_code, registration_no, inviter)) =
            self.invited_office(pool, typed).await?
        else {
            return refuse(pool, member_id, Refusal::UnknownInvite).await;
        };
        let found = match Self::look_up(
            pool,
            broker,
            identity,
            vault,
            member_id,
            zitadel_sub,
            &registration_no,
            token,
        )
        .await?
        {
            // A registration number is the office's only within its 시군구.
            Ok((found, _)) => {
                found.filter(|found| found.sigungu_code.as_deref() == Some(&*sigungu_code))
            }
            Err(claim) => return Ok(claim),
        };
        if let Some(refusal) = found.as_ref().and_then(ineligible) {
            return refuse(pool, member_id, refusal).await;
        }
        // The roster's word is the role a member starts with, never more than a 소속 공인중개사.
        let (role, roster_row) = match found.as_ref() {
            Some(found) if role(found) == "assistant" => ("assistant", found.roster_member_id),
            Some(found) => ("broker", found.roster_member_id),
            None => ("assistant", None),
        };
        let mut tx = pool.begin().await?;
        let now = current(&mut tx, brokerage_id, member_id).await?;
        if !now.as_ref().is_some_and(|row| row.2) {
            sqlx::query(
                "INSERT INTO member.brokerage_membership_version \
                 (brokerage_id, member_id, version, role, active, verified_by, verified_roster_member_id, decided_by) \
                 VALUES ($1, $2, $3, $4, true, 'invite', $5, $6)",
            )
            .bind(brokerage_id)
            .bind(member_id)
            .bind(now.as_ref().map_or(1, |row| row.0 + 1))
            .bind(role)
            .bind(roster_row)
            .bind(inviter)
            .execute(&mut *tx)
            .await?;
            audit(
                &mut tx,
                "brokerage.join",
                &format!("member:{member_id}"),
                &member_id.to_string(),
                &json!({ "brokerage_id": brokerage_id, "role": role, "invited_by": inviter }),
            )
            .await?;
        }
        let membership = sqlx::query_scalar(&self.membership)
            .bind(brokerage_id)
            .bind(member_id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Claim::Joined(membership))
    }

    /// The office the invite code `typed` names, for the member `zitadel_sub` to confirm before they join; a code
    /// that names none now is counted as a refused claim, so no one guesses codes.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn invited(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
        typed: &str,
    ) -> anyhow::Result<Invited> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(Invited::NotAMember);
        };
        if self.claims_refused_today(pool, member_id).await? {
            return Ok(Invited::TooManyFailures);
        }
        let Some((brokerage_id, ..)) = self.invited_office(pool, typed).await? else {
            refuse(pool, member_id, Refusal::UnknownInvite).await?;
            return Ok(Invited::Unknown);
        };
        let office = self
            .brokerage(pool, brokerage_id)
            .await?
            .context("an invite names an office that is not there")?;
        Ok(Invited::Office(json!({
            "brokerage_id": brokerage_id,
            "office_name": office["office_name"],
        })))
    }

    /// The current invite code of `brokerage_id` (`BrokerageInvite`), when the member `zitadel_sub` represents it; a
    /// new one when `remake`, or when it has none within its days, which ends the one before. `None` when they do not
    /// represent it (or are no member).
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn invite(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
        brokerage_id: Uuid,
        remake: bool,
    ) -> anyhow::Result<Option<Value>> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(None);
        };
        let mut tx = pool.begin().await?;
        if !represents(&mut tx, brokerage_id, member_id).await? {
            return Ok(None);
        }
        // Two remakes at once: the second waits, and makes the version after the first's.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
            .bind(brokerage_id)
            .execute(&mut *tx)
            .await?;
        let held: Option<(i32, String, DateTime<Utc>, bool)> = sqlx::query_as(
            "SELECT version, code, recorded_at, recorded_at > now() - make_interval(days => $2) \
             FROM member.brokerage_invite WHERE brokerage_id = $1 ORDER BY version DESC LIMIT 1",
        )
        .bind(brokerage_id)
        .bind(self.invite_days)
        .fetch_optional(&mut *tx)
        .await?;
        let (code, made_at) = match held {
            Some((_, code, made_at, true)) if !remake => (code, made_at),
            held => {
                let version = held.map_or(1, |(version, ..)| version + 1);
                let code = new_code();
                let made_at: DateTime<Utc> = sqlx::query_scalar(
                    "INSERT INTO member.brokerage_invite (brokerage_id, version, code, made_by) \
                     VALUES ($1, $2, $3, $4) RETURNING recorded_at",
                )
                .bind(brokerage_id)
                .bind(version)
                .bind(&code)
                .bind(member_id)
                .fetch_one(&mut *tx)
                .await?;
                audit(
                    &mut tx,
                    "brokerage.invite_made",
                    &format!("member:{member_id}"),
                    &brokerage_id.to_string(),
                    &json!({ "version": version }),
                )
                .await?;
                (code, made_at)
            }
        };
        tx.commit().await?;
        Ok(Some(json!({
            "brokerage_id": brokerage_id,
            "code": code,
            "made_at": made_at,
            "expires_at": made_at + chrono::Duration::days(i64::from(self.invite_days)),
        })))
    }

    /// The people of `brokerage_id` now (`OfficeMember`), the representative first, when the member `zitadel_sub`
    /// represents it; `None` when they do not (or are no member). Each carries their masked email (`contact_hint`),
    /// so the representative knows whom they took in; opening it is an audited read.
    ///
    /// # Errors
    /// The store cannot be read, or an email cannot be opened.
    pub async fn office_members(
        &self,
        pool: &PgPool,
        vault: &dyn Vault,
        zitadel_sub: &str,
        brokerage_id: Uuid,
    ) -> anyhow::Result<Option<Vec<Value>>> {
        use base64::Engine as _;
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(None);
        };
        let mut tx = pool.begin().await?;
        if !represents(&mut tx, brokerage_id, member_id).await? {
            return Ok(None);
        }
        let rows: Vec<OfficePerson> = sqlx::query_as(
            "SELECT s.member_id, s.role, s.recorded_at, c.contact_id, encode(c.email, 'base64') \
             FROM member.brokerage_membership_current s \
             JOIN member.member_current v ON v.member_id = s.member_id AND v.left_at IS NULL \
             JOIN member.contact_current c ON c.contact_id = v.contact_id \
             WHERE s.brokerage_id = $1 AND s.active \
             ORDER BY s.role <> 'representative', s.recorded_at, s.member_id",
        )
        .bind(brokerage_id)
        .fetch_all(&mut *tx)
        .await?;
        let mut people = Vec::with_capacity(rows.len());
        for (person, role, since, contact_id, sealed) in rows {
            let hint = match sealed {
                Some(sealed) => {
                    // Postgres's base64 breaks a line every 76 characters.
                    let sealed: String = sealed.split_whitespace().collect();
                    let sealed = base64::engine::general_purpose::STANDARD.decode(sealed)?;
                    let [_, email, _] = vault
                        .open(person, contact_id, [None, Some(&sealed), None])
                        .await?;
                    email.as_deref().and_then(email_hint)
                }
                None => None,
            };
            people.push(json!({
                "member_id": person, "role": role, "since": since, "contact_hint": hint,
            }));
        }
        let members: Vec<&Value> = people.iter().map(|person| &person["member_id"]).collect();
        audit(
            &mut tx,
            "brokerage.members_read",
            &format!("member:{member_id}"),
            &brokerage_id.to_string(),
            &json!({ "attributes": ["contact_hint"], "member_ids": members }),
        )
        .await?;
        tx.commit().await?;
        Ok(Some(people))
    }

    /// The representative `zitadel_sub` sets `member_id`'s role in `brokerage_id` (a 소속 공인중개사 or 중개보조원),
    /// or takes them out (`role` `None`): the next version names the representative, and one audit event records it.
    /// The roster's word is not asked: what an office's people do is its representative's to decide.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn change_member(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
        brokerage_id: Uuid,
        member_id: Uuid,
        role: Option<&str>,
    ) -> anyhow::Result<Changed> {
        if role.is_some_and(|role| !STAFF_ROLES.contains(&role)) {
            return Ok(Changed::Invalid);
        }
        let Some(representative) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(Changed::NotRepresentative);
        };
        let mut tx = pool.begin().await?;
        if !represents(&mut tx, brokerage_id, representative).await? {
            return Ok(Changed::NotRepresentative);
        }
        // The proof stays the version's own; only the role, or the place, changes.
        let changed = sqlx::query(
            "INSERT INTO member.brokerage_membership_version \
             (brokerage_id, member_id, version, role, active, verified_by, verified_roster_member_id, \
              staff_subject, staff_evidence, decided_by) \
             SELECT brokerage_id, member_id, version + 1, coalesce($3, role), $4, verified_by, \
                    verified_roster_member_id, staff_subject, staff_evidence, $5 \
             FROM member.brokerage_membership_current \
             WHERE brokerage_id = $1 AND member_id = $2 AND active AND role <> 'representative' \
               AND ($3::text IS NULL OR role <> $3)",
        )
        .bind(brokerage_id)
        .bind(member_id)
        .bind(role)
        .bind(role.is_some())
        .bind(representative)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed == 1 {
            audit(
                &mut tx,
                if role.is_some() {
                    "brokerage.role_set"
                } else {
                    "brokerage.remove"
                },
                &format!("member:{representative}"),
                &member_id.to_string(),
                &json!({ "brokerage_id": brokerage_id, "role": role }),
            )
            .await?;
        }
        let now: Option<Value> = sqlx::query_scalar(&self.membership)
            .bind(brokerage_id)
            .bind(member_id)
            .fetch_optional(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(match (role, now) {
            (None, None) if changed == 1 => Changed::Removed,
            (Some(_), Some(membership)) if membership["role"] != "representative" => {
                Changed::Set(membership)
            }
            _ => Changed::NoMember,
        })
    }

    /// The offices the sign-in token's member holds a place in now, or `None` when its person is no member.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn memberships(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
    ) -> anyhow::Result<Option<Vec<Value>>> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(None);
        };
        let statement = format!(
            "SELECT {} FROM member.brokerage_membership_current s \
             WHERE s.member_id = $1 AND s.active ORDER BY s.brokerage_id",
            crate::membership_object("s")
        );
        Ok(Some(
            sqlx::query_scalar(&statement)
                .bind(member_id)
                .fetch_all(pool)
                .await?,
        ))
    }
}

/// Whether `member_id` belongs to a business now.
async fn in_business(pool: &PgPool, member_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.business_membership_current WHERE member_id = $1 AND active)",
    )
    .bind(member_id)
    .fetch_one(pool)
    .await
}

/// Counts a refused claim against the member's day, with its audit event, and answers it.
async fn refuse(pool: &PgPool, member_id: Uuid, refusal: Refusal) -> anyhow::Result<Claim> {
    let mut tx = pool.begin().await?;
    sqlx::query("INSERT INTO member.brokerage_claim_failure (member_id) VALUES ($1)")
        .bind(member_id)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        "brokerage.claim_refused",
        &format!("member:{member_id}"),
        &member_id.to_string(),
        &json!({ "outcome": refusal.outcome() }),
    )
    .await?;
    tx.commit().await?;
    Ok(Claim::Refused(refusal))
}

/// A claim's or a join's answer.
fn claimed(claimed: anyhow::Result<Claim>, what: &'static str) -> Response {
    let outcome = claimed.as_ref().map_or("failed", Claim::outcome);
    tracing::info!(outcome, what);
    match claimed {
        Ok(Claim::Joined(membership)) => Json(membership).into_response(),
        Ok(Claim::NotAMember) => StatusCode::NOT_FOUND.into_response(),
        Ok(Claim::NotVerified) => StatusCode::FORBIDDEN.into_response(),
        Ok(Claim::TooManyFailures) => StatusCode::TOO_MANY_REQUESTS.into_response(),
        Ok(Claim::Unavailable) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        Ok(Claim::Refused(refusal)) => {
            let mut refused = json!({ "result": refusal.outcome() });
            if let Refusal::NoMatch(checked) = refusal {
                refused["checked"] = json!(checked);
            }
            (StatusCode::UNPROCESSABLE_ENTITY, Json(refused)).into_response()
        }
        Ok(Claim::OfficeNotInRoster) => StatusCode::CONFLICT.into_response(),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), what, "failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// `POST /v1/members/me/brokerages`: the verified 대표 claims the office the roster finds them in.
pub async fn claim(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<BrokerageClaim>,
) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    claimed(
        state
            .queries
            .claim(
                &state.pool,
                &state.broker,
                state.identity.as_deref(),
                state.vault.as_ref(),
                &subject,
                &body.registration_no,
                &body.identity_token,
            )
            .await,
        "an office claim",
    )
}

/// `POST /v1/brokerage-invites/{code}/join`: the verified member joins the office the code invites to.
pub async fn join(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(code): Path<String>,
    Json(body): Json<BrokerageJoin>,
) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    claimed(
        state
            .queries
            .join(
                &state.pool,
                &state.broker,
                state.identity.as_deref(),
                state.vault.as_ref(),
                &subject,
                &code,
                &body.identity_token,
            )
            .await,
        "an office join",
    )
}

/// `GET /v1/brokerage-invites/{code}`: the office the code invites to.
pub async fn invited(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(code): Path<String>,
) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    match state.queries.invited(&state.pool, &subject, &code).await {
        Ok(Invited::Office(office)) => Json(office).into_response(),
        Ok(Invited::NotAMember) => StatusCode::NOT_FOUND.into_response(),
        Ok(Invited::TooManyFailures) => StatusCode::TOO_MANY_REQUESTS.into_response(),
        Ok(Invited::Unknown) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "result": Refusal::UnknownInvite.outcome() })),
        )
            .into_response(),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "an invite read failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// An office's invite code for its representative: the current one, or a new one when `remake`.
async fn invite(
    state: &AppState,
    headers: &HeaderMap,
    brokerage_id: Uuid,
    remake: bool,
) -> Response {
    let subject = match subject(state, headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    match state
        .queries
        .invite(&state.pool, &subject, brokerage_id, remake)
        .await
    {
        Ok(Some(invite)) => Json(invite).into_response(),
        Ok(None) => StatusCode::FORBIDDEN.into_response(),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "an office invite failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// `GET /v1/members/me/brokerages/{brokerage_id}/invite`: the office's current invite code.
pub async fn current_invite(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(brokerage_id): Path<Uuid>,
) -> Response {
    invite(&state, &headers, brokerage_id, false).await
}

/// `POST /v1/members/me/brokerages/{brokerage_id}/invite`: a new invite code, ending the one before.
pub async fn remake_invite(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(brokerage_id): Path<Uuid>,
) -> Response {
    invite(&state, &headers, brokerage_id, true).await
}

/// `GET /v1/members/me/brokerages/{brokerage_id}/members`: the office's people now, for its representative.
pub async fn office_members(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(brokerage_id): Path<Uuid>,
) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    match state
        .queries
        .office_members(&state.pool, state.vault.as_ref(), &subject, brokerage_id)
        .await
    {
        Ok(Some(people)) => Json(people).into_response(),
        Ok(None) => StatusCode::FORBIDDEN.into_response(),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "an office's people read failed"
            );
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// A representative's change of one of their people, answered.
async fn change(
    state: &AppState,
    headers: &HeaderMap,
    (brokerage_id, member_id): (Uuid, Uuid),
    role: Option<&str>,
) -> Response {
    let subject = match subject(state, headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    match state
        .queries
        .change_member(&state.pool, &subject, brokerage_id, member_id, role)
        .await
    {
        Ok(Changed::Set(membership)) => Json(membership).into_response(),
        Ok(Changed::Removed) => StatusCode::NO_CONTENT.into_response(),
        Ok(Changed::Invalid) => StatusCode::UNPROCESSABLE_ENTITY.into_response(),
        Ok(Changed::NotRepresentative) => StatusCode::FORBIDDEN.into_response(),
        Ok(Changed::NoMember) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "an office member change failed"
            );
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// `POST /v1/members/me/brokerages/{brokerage_id}/members/{member_id}`: the representative sets a member's role.
pub async fn set_member_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(ids): Path<(Uuid, Uuid)>,
    Json(body): Json<BrokerageRoleChange>,
) -> Response {
    change(&state, &headers, ids, Some(&body.role)).await
}

/// `POST /v1/members/me/brokerages/{brokerage_id}/members/{member_id}/remove`: the representative takes a member out.
pub async fn remove_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(ids): Path<(Uuid, Uuid)>,
) -> Response {
    change(&state, &headers, ids, None).await
}

/// `GET /v1/members/me/brokerages`: the offices the caller holds a place in now (no personal value).
pub async fn memberships(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    match state.queries.memberships(&state.pool, &subject).await {
        Ok(Some(memberships)) => Json(memberships).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the member's offices read failed"
            );
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The `OpenAPI` paths of a member's office.
// One table of the office's paths: split, it would only scatter them.
#[allow(clippy::too_many_lines)]
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let (unsigned, no_member, unavailable) = (unsigned(), no_member(), unavailable());
    let code_parameter = json!({ "name": "code", "in": "path", "required": true, "description": "초대 코드(8자, 대소문자·띄어쓰기·- 는 따지지 않는다).", "schema": { "type": "string", "minLength": 1, "maxLength": 32 } });
    let refused = "거절했다(result: invalid 등록번호가 틀림, identity_refused 본인인증 토큰을 받지 않음, identity_mismatch 본인인증이 이 회원의 것이 아님, no_match 명부의 그 사무소에 그 실명이 없음, office_not_open 명부의 그 사무소가 영업중이 아님, in_business 회사(사업자)에 소속된 회원";
    let too_many = json!({ "description": "지난 하루 거절이 너무 많다(x-member.claims.failures_per_day). 본인인증도 코드도 묻지 않는다." });
    let not_representative =
        json!({ "description": "이 사무소의 대표가 아니다(또는 회원이 아니다)." });
    let ids = json!([uuid_parameter("brokerage_id"), uuid_parameter("member_id")]);
    let invite_answers = json!({
        "200": answer("사무소의 지금 초대 코드.", "BrokerageInvite"),
        "401": unsigned,
        "403": { "description": "이 사무소의 대표가 아니다(또는 회원이 아니다)." },
        "503": unavailable
    });
    let Value::Object(paths) = json!({
        "/v1/members/me/brokerages": {
            "get": {
                "operationId": "myBrokerages",
                "summary": "부른 회원이 지금 소속된 사무소들(대표·소속 공인중개사·중개보조원).",
                "security": [{ "memberToken": [] }],
                "responses": {
                    "200": crate::inbox::list("지금의 소속.", "BrokerageMembership"),
                    "401": unsigned,
                    "404": no_member,
                    "503": unavailable
                }
            },
            "post": {
                "operationId": "claimBrokerage",
                "summary": "대표의 사무소 인증: 본인인증 실명과 등록번호로 중개사 명부에서 본인을 찾는다. 명부의 그 사무소 대표면 대표로 든다. 이미 그렇게 서 있으면 그대로 답한다. 소속 공인중개사·중개보조원은 이 길이 아니라 사무소 초대 코드로 든다.",
                "security": [{ "memberToken": [] }],
                "requestBody": body("BrokerageClaim"),
                "responses": {
                    "200": answer("지금의 소속.", "BrokerageMembership"),
                    "401": unsigned,
                    "403": { "description": "본인인증한 회원이 아니다(비교할 본인인증 기록이 없다)." },
                    "404": no_member,
                    "409": { "description": "실시간 등록부에서만 찾았다. 명부에 사무소가 오른 뒤(하루 이틀) 다시 든다." },
                    "422": { "description": format!("{refused}, not_representative 명부가 그 사람을 그 사무소의 대표가 아닌 소속으로 둠: 대표에게 초대 코드를 받아 든다). 하루 실패 수에 센다.") },
                    "429": too_many,
                    "503": { "description": "로그인 토큰의 서명 키, 본인인증 기관이나 명부를 읽지 못했다." }
                }
            }
        },
        "/v1/members/me/brokerages/{brokerage_id}/invite": {
            "get": {
                "operationId": "brokerageInvite",
                "summary": "대표가 사무소의 지금 초대 코드를 본다(복사해 건넨다). 없거나 기한(x-member.invites.days)이 지났으면 새로 만든다.",
                "security": [{ "memberToken": [] }],
                "parameters": [uuid_parameter("brokerage_id")],
                "responses": invite_answers
            },
            "post": {
                "operationId": "remakeBrokerageInvite",
                "summary": "대표가 초대 코드를 다시 만든다. 옛 코드는 바로 받지 않는다. 감사 기록 하나를 남긴다.",
                "security": [{ "memberToken": [] }],
                "parameters": [uuid_parameter("brokerage_id")],
                "responses": invite_answers
            }
        },
        "/v1/members/me/brokerages/{brokerage_id}/members": {
            "get": {
                "operationId": "officeMembers",
                "summary": "대표가 사무소의 지금 소속 인원을 본다(대표 먼저). 각자 가린 이메일을 같이 준다. 감사 기록 하나를 남긴다.",
                "security": [{ "memberToken": [] }],
                "parameters": [uuid_parameter("brokerage_id")],
                "responses": {
                    "200": crate::inbox::list("지금의 소속 인원.", "OfficeMember"),
                    "401": unsigned,
                    "403": not_representative,
                    "503": unavailable
                }
            }
        },
        "/v1/members/me/brokerages/{brokerage_id}/members/{member_id}": {
            "post": {
                "operationId": "setOfficeMemberRole",
                "summary": "대표가 소속 인원의 직위(소속 공인중개사·중개보조원)를 정한다. 명부와 달라도 막지 않는다. 누가 언제 정했는지 새 판과 감사 기록에 남는다.",
                "security": [{ "memberToken": [] }],
                "parameters": ids,
                "requestBody": body("BrokerageRoleChange"),
                "responses": {
                    "200": answer("그 회원의 지금 소속.", "BrokerageMembership"),
                    "401": unsigned,
                    "403": not_representative,
                    "404": { "description": "그 사무소에 지금 그 회원이 없다(대표 자신 포함)." },
                    "422": { "description": "대표가 주는 직위가 아니다(broker 또는 assistant)." },
                    "503": unavailable
                }
            }
        },
        "/v1/members/me/brokerages/{brokerage_id}/members/{member_id}/remove": {
            "post": {
                "operationId": "removeOfficeMember",
                "summary": "대표가 소속 인원을 내보낸다. 누가 언제 했는지 새 판과 감사 기록에 남는다.",
                "security": [{ "memberToken": [] }],
                "parameters": ids,
                "responses": {
                    "204": { "description": "내보냈다." },
                    "401": unsigned,
                    "403": not_representative,
                    "404": { "description": "그 사무소에 지금 그 회원이 없다(대표 자신 포함)." },
                    "503": unavailable
                }
            }
        },
        "/v1/brokerage-invites/{code}": {
            "get": {
                "operationId": "invitedBrokerage",
                "summary": "초대 코드가 부르는 사무소: 합류 전에 회원이 확인한다. 없는 코드는 하루 실패 수에 센다.",
                "security": [{ "memberToken": [] }],
                "parameters": [code_parameter],
                "responses": {
                    "200": answer("코드가 부르는 사무소.", "InvitedBrokerage"),
                    "401": unsigned,
                    "404": no_member,
                    "422": { "description": "result: unknown_invite 지금 어느 사무소의 코드도 아니다(다시 만들어 끝난 코드 포함). 하루 실패 수에 센다." },
                    "429": too_many,
                    "503": unavailable
                }
            }
        },
        "/v1/brokerage-invites/{code}/join": {
            "post": {
                "operationId": "joinBrokerage",
                "summary": "초대 코드로 사무소에 합류한다. 코드가 대표의 동의라서 대표가 받는 단계는 없다. 본인인증 실명이 명부의 그 사무소에 있으면 명부의 직위로, 없으면 중개보조원으로 시작하고, 직위는 대표가 바꾼다. 이미 소속이면 그대로 답한다.",
                "security": [{ "memberToken": [] }],
                "parameters": [code_parameter],
                "requestBody": body("BrokerageJoin"),
                "responses": {
                    "200": answer("지금의 소속.", "BrokerageMembership"),
                    "401": unsigned,
                    "403": { "description": "본인인증한 회원이 아니다(비교할 본인인증 기록이 없다)." },
                    "404": no_member,
                    "422": { "description": "거절했다(result: identity_refused 본인인증 토큰을 받지 않음, identity_mismatch 본인인증이 이 회원의 것이 아님, office_not_open 명부의 그 사무소가 영업중이 아님, unknown_invite 지금 어느 사무소의 코드도 아님, in_business 회사(사업자)에 소속된 회원). 하루 실패 수에 센다." },
                    "429": too_many,
                    "503": { "description": "로그인 토큰의 서명 키, 본인인증 기관이나 명부를 읽지 못했다." }
                }
            }
        }
    }) else {
        unreachable!("a JSON object literal")
    };
    paths
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_roster_row_names_the_members_role() {
        let found = |kind: &str, position: &str| catalog_domain::real_estate_broker::BrokerMatch {
            member_kind_name: Some(kind.to_owned()),
            position_name: Some(position.to_owned()),
            registration_no: "99999-2099-00001".to_owned(),
            office_name: None,
            office_status_name: None,
            data_reference_date: None,
            sigungu_code: Some("99999".to_owned()),
            roster_member_id: Some(1),
        };
        assert_eq!(super::role(&found("공인중개사", "대표")), "representative");
        assert_eq!(super::role(&found("공인중개사", "일반")), "broker");
        assert_eq!(super::role(&found("중개인", "일반")), "broker");
        assert_eq!(super::role(&found("중개보조원", "일반")), "assistant");
    }

    #[test]
    fn only_an_open_office_takes_its_people_assistants_too() {
        use super::Refusal;
        let found =
            |kind: &str, status: Option<&str>| catalog_domain::real_estate_broker::BrokerMatch {
                member_kind_name: Some(kind.to_owned()),
                position_name: Some("일반".to_owned()),
                registration_no: "99999-2099-00001".to_owned(),
                office_name: None,
                office_status_name: status.map(str::to_owned),
                data_reference_date: None,
                sigungu_code: Some("99999".to_owned()),
                roster_member_id: Some(1),
            };
        assert_eq!(
            super::ineligible(&found("공인중개사", Some("영업중"))),
            None
        );
        assert_eq!(
            super::ineligible(&found("중개보조원", Some("영업중"))),
            None
        );
        for status in [Some("휴업"), Some("업무정지"), None] {
            assert_eq!(
                super::ineligible(&found("공인중개사", status)),
                Some(Refusal::OfficeNotOpen)
            );
        }
    }

    #[test]
    fn an_invite_code_is_eight_unmistakable_letters_read_however_typed() {
        for _ in 0..100 {
            let made = super::new_code();
            assert_eq!(super::code(&made).as_deref(), Some(made.as_str()));
        }
        assert_eq!(super::code("k7qm-2xrd").as_deref(), Some("K7QM2XRD"));
        assert_eq!(super::code(" K7QM 2XRD ").as_deref(), Some("K7QM2XRD"));
        assert_eq!(super::code("ILO00000").as_deref(), Some("11000000"));
        assert_eq!(super::code("K7QM2XR"), None);
        assert_eq!(super::code("K7QM2XRU"), None);
        assert_eq!(super::code("K7QM2XRDX"), None);
    }
}
