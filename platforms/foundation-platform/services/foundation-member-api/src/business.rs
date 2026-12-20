//! A member's business, for the business owner who lists their own property without a broker.
//!
//! A claim is the National Tax Service's 진위확인 of the business number, the opening date, the 대표's name, the trade
//! name and the address together: the name is the member's identity verification's (본인인증), compared and never kept,
//! and the business must be open. A confirmed claim waits, kept with the business's facts, until the lane
//! `business_claim_place` places its address; then [`Queries::decide_placed_claims`] refuses a broker office's
//! (`x-member.broker_office`), leaves one whose business another member represents to staff, and puts the member in
//! the others. Refused claims count against the member's day with an office claim's (`x-member.claims`).

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::Context as _;

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use catalog_domain::real_estate_broker::unit_key;
use chrono::NaiveDate;
use outbound_http_infrastructure::{record_response, ProviderRate};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::time::Instant;
use uuid::Uuid;

use crate::identity::{IdentityError, IdentityVerifier};
use crate::inbox::{list, no_member, unavailable, unsigned};
use crate::staff::{evidence, failed, is_member, staff_subject};
use crate::vault::Vault;
use crate::{answer, audit, body, subject, uuid_parameter, AppState, Queries};

/// The body of a business claim (`BusinessClaim` of the contract). No `Debug`: the token names a person.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusinessClaim {
    /// The business registration number, ten digits.
    pub business_no: String,
    /// The opening date on the registration certificate (`YYYY-MM-DD`).
    pub start_date: String,
    /// The trade name as the certificate writes it.
    pub trade_name: String,
    /// The business's address as the certificate writes it.
    pub address: String,
    /// The identity verification's result token.
    pub identity_token: String,
}

/// What the tax office's record says of a business number, its opening date, its 대표's name, its trade name and its
/// address.
#[derive(Debug, PartialEq, Eq)]
pub enum Registered {
    /// They match, and the business is open (계속사업자).
    Open,
    /// They match, and the business is suspended (휴업자).
    Suspended,
    /// They match, and the business is closed (폐업자).
    Closed,
    /// The record does not hold that number with that opening date, name, trade name and address.
    NoMatch,
}

/// What a claim asks the tax office: all must match.
pub struct Asked<'a> {
    /// The business number, ten digits.
    pub business_no: &'a str,
    /// The opening date.
    pub start_date: NaiveDate,
    /// The 대표's name.
    pub name: &'a str,
    /// The trade name.
    pub trade_name: &'a str,
    /// The address.
    pub address: &'a str,
}

/// The tax office's record of businesses.
#[async_trait::async_trait]
pub trait BusinessRegistry: Send + Sync {
    /// Whether the record holds the business `asked` names, every value matching, and its standing.
    ///
    /// # Errors
    /// The record could not be asked, or answered what it does not document.
    async fn validate(&self, asked: &Asked<'_>) -> anyhow::Result<Registered>;
}

/// The National Tax Service's 진위확인 (`api.odcloud.kr nts-businessman/v1/validate`), at the pace it answers.
pub struct NtsRegistry {
    client: reqwest::Client,
    url: String,
    service_key: String,
    rate: ProviderRate,
}

/// The validate operation of the tax office's API.
pub const NTS_VALIDATE_URL: &str = "https://api.odcloud.kr/api/nts-businessman/v1/validate";

/// The longest a member's claim waits for the tax office: past it the claim is unavailable, never refused.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);

impl NtsRegistry {
    /// The registry at `url` with the data.go.kr service key.
    ///
    /// # Errors
    /// The HTTP client cannot be built.
    pub fn new(url: &str, service_key: String) -> anyhow::Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder().timeout(ANSWER_WITHIN).build()?,
            url: url.to_owned(),
            service_key,
            rate: ProviderRate::new("nts-businessman"),
        })
    }
}

impl NtsRegistry {
    /// Posts `body` to the operation at `url` under the provider's pace, waiting for it at most `within`, and reads its
    /// JSON answer.
    async fn ask(&self, url: &str, body: &Value, within: Duration) -> anyhow::Result<Value> {
        // No fixed spacing: the provider's slow-down signals set the pace.
        if !self.rate.acquire_by(Instant::now() + within).await {
            anyhow::bail!("the tax office asked to slow down");
        }
        let sent = self
            .client
            .post(url)
            .query(&[("serviceKey", self.service_key.as_str())])
            .json(body)
            .send()
            .await;
        record_response(&self.rate, &sent);
        // Never the error's text: its URL carries the service key.
        let response = sent.map_err(|error| {
            anyhow::anyhow!(
                "the tax office could not be reached (timeout: {})",
                error.is_timeout()
            )
        })?;
        let status = response.status();
        anyhow::ensure!(status.is_success(), "the tax office answered {status}");
        response
            .json()
            .await
            .map_err(|_| anyhow::anyhow!("the tax office answered no JSON"))
    }
}

#[async_trait::async_trait]
impl BusinessRegistry for NtsRegistry {
    async fn validate(&self, asked: &Asked<'_>) -> anyhow::Result<Registered> {
        // A member does not wait past ANSWER_WITHIN. p_nm2 stays out: it is a foreign 대표's Korean name, never a
        // second 대표's (v1.1.0's notes).
        let body = json!({ "businesses": [{
            "b_no": asked.business_no,
            "start_dt": asked.start_date.format("%Y%m%d").to_string(),
            "p_nm": asked.name,
            "b_nm": asked.trade_name,
            "b_adr": asked.address,
        }] });
        registered(&self.ask(&self.url, &body, ANSWER_WITHIN).await?)
    }
}

/// The tax office's standing of a business by its number alone (상태조회), for one whose opening date nobody holds:
/// it says nothing of who represents it.
#[async_trait::async_trait]
pub trait BusinessStatus: Send + Sync {
    /// The standing of `business_no`: `NoMatch` when the tax office holds no such number.
    ///
    /// # Errors
    /// The record could not be asked, or answered what it does not document.
    async fn status(&self, business_no: &str) -> anyhow::Result<Registered>;

    /// The standing of each of `numbers`, at most [`STATUS_BATCH`] of them, by number; a number the answer leaves out
    /// is not in the map.
    ///
    /// # Errors
    /// The record could not be asked, or answered what it does not document.
    async fn statuses(&self, numbers: &[String]) -> anyhow::Result<BTreeMap<String, Registered>> {
        let mut found = BTreeMap::new();
        for number in numbers {
            found.insert(number.clone(), self.status(number).await?);
        }
        Ok(found)
    }
}

/// The most numbers one status call takes (data.go.kr's 상태조회: 100).
pub const STATUS_BATCH: usize = 100;

/// The status operation of the tax office's API.
pub const NTS_STATUS_URL: &str = "https://api.odcloud.kr/api/nts-businessman/v1/status";

/// The longest a run that no person waits on waits for the tax office to let it ask again.
const RUN_WAITS_WITHIN: Duration = Duration::from_secs(60);

#[async_trait::async_trait]
impl BusinessStatus for NtsRegistry {
    async fn status(&self, business_no: &str) -> anyhow::Result<Registered> {
        let mut found = self.statuses(&[business_no.to_owned()]).await?;
        found
            .remove(business_no)
            .context("the tax office answered nothing of the number")
    }

    async fn statuses(&self, numbers: &[String]) -> anyhow::Result<BTreeMap<String, Registered>> {
        anyhow::ensure!(
            numbers.len() <= STATUS_BATCH,
            "more numbers than one call takes"
        );
        let body = json!({ "b_no": numbers });
        standings(&self.ask(NTS_STATUS_URL, &body, RUN_WAITS_WITHIN).await?)
    }
}

/// The standing of each number an answer of the status operation gives, or why it is not one it documents.
fn standings(answer: &Value) -> anyhow::Result<BTreeMap<String, Registered>> {
    anyhow::ensure!(
        answer["status_code"] == "OK",
        "the tax office answered status_code {}",
        answer["status_code"]
    );
    let mut found = BTreeMap::new();
    for business in answer["data"].as_array().into_iter().flatten() {
        let number = business["b_no"]
            .as_str()
            .context("the tax office answered a standing without its number")?;
        let standing = match business["b_stt_cd"].as_str() {
            Some("01") => Registered::Open,
            Some("02") => Registered::Suspended,
            Some("03") => Registered::Closed,
            // An unregistered number answers an empty code.
            Some("") => Registered::NoMatch,
            other => anyhow::bail!("the tax office answered b_stt_cd {other:?}"),
        };
        found.insert(number.to_owned(), standing);
    }
    Ok(found)
}

/// The standing an answer of the validate operation gives, or why it is not one it documents.
fn registered(answer: &Value) -> anyhow::Result<Registered> {
    anyhow::ensure!(
        answer["status_code"] == "OK",
        "the tax office answered status_code {}",
        answer["status_code"]
    );
    let business = &answer["data"][0];
    match business["valid"].as_str() {
        Some("02") => Ok(Registered::NoMatch),
        Some("01") => match business["status"]["b_stt_cd"].as_str() {
            Some("01") => Ok(Registered::Open),
            Some("02") => Ok(Registered::Suspended),
            Some("03") => Ok(Registered::Closed),
            other => anyhow::bail!("the tax office answered b_stt_cd {other:?}"),
        },
        other => anyhow::bail!("the tax office answered valid {other:?}"),
    }
}

/// Why a business claim was refused, counted against the member's day.
#[derive(Debug, PartialEq, Eq)]
pub enum BusinessRefusal {
    /// The number or the date is not one the record could hold, or the trade name or the address is empty or too long.
    Invalid,
    /// The verification agency refused the token.
    IdentityRefused,
    /// The verification names another person than the member's own.
    IdentityMismatch,
    /// The record does not hold that number with that opening date, name, trade name and address.
    NoMatch,
    /// The business is suspended.
    Suspended,
    /// The business is closed.
    Closed,
}

impl BusinessRefusal {
    /// The refusal's name, what an answer and a log may say.
    #[must_use]
    pub const fn outcome(&self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::IdentityRefused => "identity_refused",
            Self::IdentityMismatch => "identity_mismatch",
            Self::NoMatch => "no_match",
            Self::Suspended => "suspended",
            Self::Closed => "closed",
        }
    }
}

/// What a business claim came to.
#[derive(Debug)]
pub enum BusinessClaimed {
    /// The member represents the business already: the membership as it stands.
    Joined(Value),
    /// The tax office confirmed it: the claim as it stands (`BusinessClaimState`), checking or left to staff.
    Claimed(Value),
    /// The sign-in has no member, or they left.
    NotAMember,
    /// The member has no identity verification on record to compare with.
    NotVerified,
    /// The member's claims were refused too often in the last day.
    TooManyFailures,
    /// The verification agency or the tax office could not answer.
    Unavailable,
    /// Refused, and counted.
    Refused(BusinessRefusal),
}

impl BusinessClaimed {
    /// The outcome's name, what a log may say of a claim.
    #[must_use]
    pub const fn outcome(&self) -> &'static str {
        match self {
            Self::Joined(_) => "joined",
            Self::Claimed(_) => "claimed",
            Self::NotAMember => "not_a_member",
            Self::NotVerified => "not_verified",
            Self::TooManyFailures => "too_many_failures",
            Self::Unavailable => "unavailable",
            Self::Refused(refusal) => refusal.outcome(),
        }
    }
}

/// A business membership of the current version `alias` of `member.business_membership_current` joined to
/// `member.business b`, as `BusinessMembership`.
pub(crate) fn business_membership_object(alias: &str) -> String {
    format!(
        "jsonb_build_object('business_id', {alias}.business_id, 'member_id', {alias}.member_id, \
         'business_no', b.business_no, 'verified_by', {alias}.verified_by, 'since', {alias}.recorded_at)"
    )
}

impl Queries {
    /// Claims the business `claim` names for the member `zitadel_sub`, by the identity verification its token redeems:
    /// its CI must be the member's own on record, and the tax office must hold the business with its name as the
    /// 대표 and the claim's trade name and address, open. A business the member represents already answers its
    /// membership; a confirmed claim is kept, checking, or left to staff at once when another member represents the
    /// business.
    ///
    /// # Errors
    /// The store cannot be read or written, or the vault cannot make the CI's HMAC.
    // One claim's steps in order: splitting them would only pass their state around.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub async fn claim_business(
        &self,
        pool: &PgPool,
        registry: Option<&dyn BusinessRegistry>,
        identity: Option<&dyn IdentityVerifier>,
        vault: &dyn Vault,
        zitadel_sub: &str,
        claim: &BusinessClaim,
    ) -> anyhow::Result<BusinessClaimed> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(BusinessClaimed::NotAMember);
        };
        if self.claims_refused_today(pool, member_id).await? {
            return Ok(BusinessClaimed::TooManyFailures);
        }
        let (Some(registry), Some(identity)) = (registry, identity) else {
            return Ok(BusinessClaimed::Unavailable);
        };
        let person = match identity.verify(zitadel_sub, &claim.identity_token).await {
            Ok(person) => person,
            Err(IdentityError::Refused) => {
                return refuse(pool, member_id, BusinessRefusal::IdentityRefused).await
            }
            Err(IdentityError::Unavailable(why)) => {
                tracing::warn!(why, "the identity verification agency could not be asked");
                return Ok(BusinessClaimed::Unavailable);
            }
        };
        let held: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT ci_hmac FROM member.identity_verification WHERE member_id = $1",
        )
        .bind(member_id)
        .fetch_optional(pool)
        .await?;
        let Some(held) = held else {
            return Ok(BusinessClaimed::NotVerified);
        };
        if vault.identity(&person.ci).await? != held {
            return refuse(pool, member_id, BusinessRefusal::IdentityMismatch).await;
        }
        let business_no = claim.business_no.trim();
        let (trade_name, address) = (claim.trade_name.trim(), claim.address.trim());
        let (true, true, true, Ok(start_date)) = (
            ten_digits(business_no),
            (1..=200).contains(&trade_name.chars().count()),
            (1..=300).contains(&address.chars().count()),
            NaiveDate::parse_from_str(claim.start_date.trim(), "%Y-%m-%d"),
        ) else {
            return refuse(pool, member_id, BusinessRefusal::Invalid).await;
        };
        let statement = format!(
            "SELECT {} FROM member.business_membership_current s JOIN member.business b USING (business_id) \
             WHERE b.business_no = $1 AND s.member_id = $2 AND s.active",
            business_membership_object("s")
        );
        let standing: Option<Value> = sqlx::query_scalar(&statement)
            .bind(business_no)
            .bind(member_id)
            .fetch_optional(pool)
            .await?;
        if let Some(membership) = standing {
            return Ok(BusinessClaimed::Joined(membership));
        }
        let registered = registry
            .validate(&Asked {
                business_no,
                start_date,
                name: &person.name,
                trade_name,
                address,
            })
            .await;
        let refusal = match registered {
            Ok(Registered::Open) => None,
            Ok(Registered::NoMatch) => Some(BusinessRefusal::NoMatch),
            Ok(Registered::Suspended) => Some(BusinessRefusal::Suspended),
            Ok(Registered::Closed) => Some(BusinessRefusal::Closed),
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "the tax office could not be asked"
                );
                return Ok(BusinessClaimed::Unavailable);
            }
        };
        if let Some(refusal) = refusal {
            return refuse(pool, member_id, refusal).await;
        }
        // The roster offices whose 대표 is this person: all that is kept of the name (x-member.broker_office).
        let named_offices: Vec<String> = sqlx::query_scalar(
            "SELECT sigungu_code || ':' || registration_no FROM member.real_estate_broker_office \
             WHERE retired_by_load_id IS NULL AND regexp_replace($1, '\\s', '', 'g') = ANY (regexp_split_to_array( \
                   regexp_replace(coalesce(representative_name, ''), '\\s', '', 'g'), '[,·/]'))",
        )
        .bind(&person.name)
        .fetch_all(pool)
        .await?;
        drop(person);
        let claim_id = Uuid::now_v7();
        let mut tx = pool.begin().await?;
        sqlx::query(
            "INSERT INTO member.business_claim \
             (claim_id, member_id, business_no, start_date, trade_name, address, address_unit, named_offices) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(claim_id)
        .bind(member_id)
        .bind(business_no)
        .bind(start_date)
        .bind(trade_name)
        .bind(address)
        .bind(unit_key(address))
        .bind(&named_offices)
        .execute(&mut *tx)
        .await?;
        audit(
            &mut tx,
            "business.claim",
            &format!("member:{member_id}"),
            &member_id.to_string(),
            &json!({ "claim_id": claim_id }),
        )
        .await?;
        if represented_by_another(&mut tx, business_no, member_id).await? {
            decide(&mut tx, claim_id, member_id, &Decided::Represented).await?;
        }
        let state = claim_state(&mut tx, claim_id).await?;
        tx.commit().await?;
        Ok(BusinessClaimed::Claimed(state))
    }

    /// The member's ten newest business claims, the newest first, or `None` when the sign-in token's person is no
    /// member.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn business_claims(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
    ) -> anyhow::Result<Option<Vec<Value>>> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(None);
        };
        let statement = format!(
            "SELECT {CLAIM_STATE} FROM member.business_claim c {CLAIM_JOINS} \
             WHERE c.member_id = $1 ORDER BY c.recorded_at DESC LIMIT 10"
        );
        Ok(Some(
            sqlx::query_scalar(&statement)
                .bind(member_id)
                .fetch_all(pool)
                .await?,
        ))
    }

    /// Decides each claim whose address the lane `business_claim_place` placed and that has no decision yet, the
    /// oldest first, up to a page: a broker office's is refused (`x-member.broker_office`), one whose business another
    /// member represents is left to staff, and the member of any other joins its business. How many were decided.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn decide_placed_claims(&self, pool: &PgPool) -> anyhow::Result<usize> {
        let placed: Vec<PlacedClaim> =
            sqlx::query_as(
                "SELECT c.claim_id, c.member_id, c.business_no, c.trade_name, c.address_unit, c.named_offices, \
                        p.place_id \
                 FROM member.business_claim c JOIN member.business_claim_place p USING (claim_id) \
                 WHERE NOT EXISTS (SELECT FROM member.business_claim_decision d WHERE d.claim_id = c.claim_id) \
                 ORDER BY c.recorded_at LIMIT 100",
            )
            .fetch_all(pool)
            .await?;
        let decided = placed.len();
        for PlacedClaim {
            claim_id,
            member_id,
            business_no,
            trade_name,
            address_unit: unit,
            named_offices: named,
            place_id,
        } in placed
        {
            let mut tx = pool.begin().await?;
            let by_name = self.broker_words(&trade_name);
            let (office, unchecked) = match (place_id, unit) {
                (Some(place_id), Some(unit)) => (
                    self.broker_office(&mut tx, &place_id, &unit, by_name, &named)
                        .await?,
                    false,
                ),
                // An address that cannot be compared passes only when nothing says broker.
                _ => (None, by_name || !named.is_empty()),
            };
            let decided = if let Some((sigungu_code, registration_no, matched_by)) = office {
                Decided::BrokerOffice {
                    sigungu_code,
                    registration_no,
                    matched_by,
                }
            } else if unchecked {
                Decided::AddressUnchecked
            } else if represented_by_another(&mut tx, &business_no, member_id).await? {
                Decided::Represented
            } else {
                Decided::Joined(business_no)
            };
            decide(&mut tx, claim_id, member_id, &decided).await?;
            tx.commit().await?;
        }
        Ok(decided)
    }

    /// Whether `trade_name`, its spaces removed, holds a word of a broker office's name (x-member.broker_office).
    fn broker_words(&self, trade_name: &str) -> bool {
        let compact: String = trade_name.chars().filter(|c| !c.is_whitespace()).collect();
        self.broker_office_words
            .iter()
            .any(|word| compact.contains(word.as_str()))
    }

    /// The open roster office at `place_id` and `unit` that makes a claim a broker office's: by a word of its trade
    /// name (`by_name`), else by its 대표 among `named` (x-member.broker_office). Its key and what matched.
    async fn broker_office(
        &self,
        tx: &mut sqlx::PgConnection,
        place_id: &str,
        unit: &str,
        by_name: bool,
        named: &[String],
    ) -> sqlx::Result<Option<(String, String, &'static str)>> {
        let office: Option<(String, String)> = sqlx::query_as(
            "SELECT sigungu_code, registration_no FROM member.real_estate_broker_office \
             WHERE retired_by_load_id IS NULL AND status_name = $1 AND place_id = $2 AND address_unit = $3 \
               AND ($4 OR sigungu_code || ':' || registration_no = ANY ($5)) \
             ORDER BY sigungu_code, registration_no LIMIT 1",
        )
        .bind(&self.broker_office_open)
        .bind(place_id)
        .bind(unit)
        .bind(by_name)
        .bind(named)
        .fetch_optional(&mut *tx)
        .await?;
        Ok(office.map(|(sigungu_code, registration_no)| {
            let matched_by = if by_name {
                "trade_name"
            } else {
                "representative"
            };
            (sigungu_code, registration_no, matched_by)
        }))
    }

    /// The businesses the sign-in token's member represents now, or `None` when its person is no member.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn businesses(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
    ) -> anyhow::Result<Option<Vec<Value>>> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(None);
        };
        let statement = format!(
            "SELECT {} FROM member.business_membership_current s JOIN member.business b USING (business_id) \
             WHERE s.member_id = $1 AND s.active ORDER BY s.business_id",
            business_membership_object("s")
        );
        Ok(Some(
            sqlx::query_scalar(&statement)
                .bind(member_id)
                .fetch_all(pool)
                .await?,
        ))
    }

    /// The membership of `member_id` in `business_id` when they represent it now, or `None`.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn business_membership(
        &self,
        pool: &PgPool,
        business_id: Uuid,
        member_id: Uuid,
    ) -> anyhow::Result<Option<Value>> {
        // `suspended`: the tax office last said the business is suspended (휴업), and the listing service takes no new
        // listing for it.
        let statement = format!(
            "SELECT {} || jsonb_build_object('suspended', EXISTS (SELECT FROM member.business_standing_current t \
             WHERE t.business_id = s.business_id AND t.standing = 'suspended')) \
             FROM member.business_membership_current s JOIN member.business b USING (business_id) \
             WHERE s.business_id = $1 AND s.member_id = $2 AND s.active",
            business_membership_object("s")
        );
        Ok(sqlx::query_scalar(&statement)
            .bind(business_id)
            .bind(member_id)
            .fetch_optional(pool)
            .await?)
    }

    /// Whether the member's claims were refused `x-member.claims.failures_per_day` times in the last day, office and
    /// business claims together.
    pub(crate) async fn claims_refused_today(
        &self,
        pool: &PgPool,
        member_id: Uuid,
    ) -> sqlx::Result<bool> {
        let failures: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM member.brokerage_claim_failure \
             WHERE member_id = $1 AND failed_at > now() - interval '1 day'",
        )
        .bind(member_id)
        .fetch_one(pool)
        .await?;
        Ok(failures >= self.claim_failures_per_day)
    }
}

/// The business `business_no` names, made on its first member.
pub(crate) async fn business(tx: &mut sqlx::PgConnection, business_no: &str) -> sqlx::Result<Uuid> {
    sqlx::query(
        "INSERT INTO member.business (business_id, business_no) VALUES ($1, $2) ON CONFLICT (business_no) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(business_no)
    .execute(&mut *tx)
    .await?;
    sqlx::query_scalar("SELECT business_id FROM member.business WHERE business_no = $1")
        .bind(business_no)
        .fetch_one(&mut *tx)
        .await
}

/// Puts `member_id` in `business_id` unless they already represent it, with its audit event: by the tax office's
/// record (`staff` none), or by the staff member `(subject, memo)` on the documents they checked; another member the
/// old Gongzzang's import placed there leaves it by the same decision. Whether a version was added.
pub(crate) async fn place(
    tx: &mut sqlx::PgConnection,
    business_id: Uuid,
    member_id: Uuid,
    staff: Option<(&str, &str)>,
) -> anyhow::Result<bool> {
    let now: Option<(i32, bool)> = sqlx::query_as(
        "SELECT version, active FROM member.business_membership_current WHERE business_id = $1 AND member_id = $2",
    )
    .bind(business_id)
    .bind(member_id)
    .fetch_optional(&mut *tx)
    .await?;
    if now.is_some_and(|(_, active)| active) {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO member.business_membership_version \
         (business_id, member_id, version, active, verified_by, staff_subject, staff_evidence) \
         VALUES ($1, $2, $3, true, $4, $5, $6)",
    )
    .bind(business_id)
    .bind(member_id)
    .bind(now.map_or(1, |(version, _)| version + 1))
    .bind(if staff.is_some() { "staff" } else { "nts" })
    .bind(staff.map(|(subject, _)| subject))
    .bind(staff.map(|(_, memo)| memo))
    .execute(&mut *tx)
    .await?;
    let version = now.map_or(1, |(version, _)| version + 1);
    let (action, actor) = match staff {
        Some((subject, _)) => ("business.staff_place", format!("staff:{subject}")),
        None => ("business.join", format!("member:{member_id}")),
    };
    // A staff memo stays on the version; the event names that version and that it has one.
    audit(
        &mut *tx,
        action,
        &actor,
        &member_id.to_string(),
        &json!({ "business_id": business_id, "version": version, "evidence": staff.is_some() }),
    )
    .await?;
    // The old Gongzzang's import placed its 대표 without the opening date: a verification that had it takes the place.
    let imported: Vec<(Uuid, i32)> = sqlx::query_as(
        "SELECT member_id, version FROM member.business_membership_current \
         WHERE business_id = $1 AND member_id <> $2 AND active AND verified_by = 'gongzzang-import'",
    )
    .bind(business_id)
    .bind(member_id)
    .fetch_all(&mut *tx)
    .await?;
    for (other, version) in imported {
        sqlx::query(
            "INSERT INTO member.business_membership_version \
             (business_id, member_id, version, active, verified_by, staff_subject, staff_evidence) \
             VALUES ($1, $2, $3, false, $4, $5, $6)",
        )
        .bind(business_id)
        .bind(other)
        .bind(version + 1)
        .bind(if staff.is_some() { "staff" } else { "nts" })
        .bind(staff.map(|(subject, _)| subject))
        .bind(staff.map(|(_, memo)| memo))
        .execute(&mut *tx)
        .await?;
        audit(
            &mut *tx,
            "business.import_superseded",
            &actor,
            &other.to_string(),
            &json!({ "business_id": business_id, "version": version + 1, "by": member_id }),
        )
        .await?;
    }
    Ok(true)
}

/// A claim as `BusinessClaimState`, of `member.business_claim c` left-joined to `member.business_claim_decision d`.
const CLAIM_STATE: &str = "jsonb_build_object('claim_id', c.claim_id, 'business_no', c.business_no, \
    'trade_name', c.trade_name, 'state', CASE r.approved WHEN true THEN 'joined' WHEN false THEN 'refused' \
    ELSE coalesce(d.outcome, 'checking') END, 'claimed_at', c.recorded_at, \
    'decided_at', coalesce(r.reviewed_at, d.decided_at))";

/// The joins `CLAIM_STATE` reads a claim `c` through: its decision `d` and staff's review `r`.
const CLAIM_JOINS: &str = "LEFT JOIN member.business_claim_decision d USING (claim_id) \
    LEFT JOIN member.business_claim_review r USING (claim_id)";

/// The claim `claim_id` as it stands.
async fn claim_state(tx: &mut sqlx::PgConnection, claim_id: Uuid) -> sqlx::Result<Value> {
    sqlx::query_scalar(&format!(
        "SELECT {CLAIM_STATE} FROM member.business_claim c {CLAIM_JOINS} WHERE c.claim_id = $1"
    ))
    .bind(claim_id)
    .fetch_one(&mut *tx)
    .await
}

/// Whether a member other than `member_id` represents the business `business_no` now: a claim then waits for staff,
/// and the 대표 standing stays (owner 2026-12-21). The old Gongzzang's import's 대표 is none: a verified claim takes
/// its place (`place`).
async fn represented_by_another(
    tx: &mut sqlx::PgConnection,
    business_no: &str,
    member_id: Uuid,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.business_membership_current s JOIN member.business b USING (business_id) \
         WHERE b.business_no = $1 AND s.member_id <> $2 AND s.active AND s.verified_by <> 'gongzzang-import')",
    )
    .bind(business_no)
    .bind(member_id)
    .fetch_one(&mut *tx)
    .await
}

/// A confirmed claim the lane placed, waiting for its decision.
#[derive(sqlx::FromRow)]
struct PlacedClaim {
    claim_id: Uuid,
    member_id: Uuid,
    business_no: String,
    trade_name: String,
    address_unit: Option<String>,
    named_offices: Vec<String>,
    place_id: Option<String>,
}

/// What a confirmed claim came to.
enum Decided {
    /// The member joins the business of this number.
    Joined(String),
    /// The roster office of this key at the claim's address makes it a broker office's, by this match.
    BrokerOffice {
        sigungu_code: String,
        registration_no: String,
        matched_by: &'static str,
    },
    /// Another member represents the business: staff decide.
    Represented,
    /// The address could not be compared, and the trade name or the roster says broker: staff decide.
    AddressUnchecked,
}

/// Records what the claim `claim_id` of `member_id` came to, once, with its audit event, and puts the member in the
/// business when it joins. A claim decided already is left as it is.
async fn decide(
    tx: &mut sqlx::PgConnection,
    claim_id: Uuid,
    member_id: Uuid,
    decided: &Decided,
) -> anyhow::Result<()> {
    let (outcome, office) = match decided {
        Decided::Joined(_) => ("joined", None),
        Decided::BrokerOffice {
            sigungu_code,
            registration_no,
            matched_by,
        } => (
            "broker_office",
            Some((sigungu_code, registration_no, *matched_by)),
        ),
        Decided::Represented => ("represented", None),
        Decided::AddressUnchecked => ("address_unchecked", None),
    };
    let recorded = sqlx::query(
        "INSERT INTO member.business_claim_decision \
         (claim_id, outcome, office_sigungu_code, office_registration_no, matched_by) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (claim_id) DO NOTHING",
    )
    .bind(claim_id)
    .bind(outcome)
    .bind(office.map(|(sigungu, _, _)| sigungu))
    .bind(office.map(|(_, registration, _)| registration))
    .bind(office.map(|(_, _, matched_by)| matched_by))
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if recorded == 0 {
        return Ok(());
    }
    audit(
        &mut *tx,
        "business.claim_decided",
        "member:system",
        &member_id.to_string(),
        &json!({ "claim_id": claim_id, "outcome": outcome }),
    )
    .await?;
    if let Decided::Joined(business_no) = decided {
        let business_id = business(&mut *tx, business_no).await?;
        place(&mut *tx, business_id, member_id, None).await?;
    }
    Ok(())
}

/// Decides the placed business claims every [`DECIDE_EVERY`] while the service runs; a pass that fails is tried again at
/// the next.
pub async fn decide_claims(pool: PgPool, queries: std::sync::Arc<Queries>) {
    let mut every = tokio::time::interval(DECIDE_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        match queries.decide_placed_claims(&pool).await {
            Ok(0) => {}
            Ok(decided) => tracing::info!(decided, "business claims decided"),
            Err(error) => tracing::warn!(
                error = format!("{error:#}"),
                "business claims were not decided"
            ),
        }
    }
}

/// How often the placed claims are looked for: the lane places a claim within minutes of it, so seconds more are
/// nothing to a member watching '확인 중'.
const DECIDE_EVERY: Duration = Duration::from_secs(15);

/// Counts a refused claim against the member's day, with its audit event, and answers it.
async fn refuse(
    pool: &PgPool,
    member_id: Uuid,
    refusal: BusinessRefusal,
) -> anyhow::Result<BusinessClaimed> {
    let mut tx = pool.begin().await?;
    sqlx::query("INSERT INTO member.brokerage_claim_failure (member_id) VALUES ($1)")
        .bind(member_id)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        "business.claim_refused",
        &format!("member:{member_id}"),
        &member_id.to_string(),
        &json!({ "outcome": refusal.outcome() }),
    )
    .await?;
    tx.commit().await?;
    Ok(BusinessClaimed::Refused(refusal))
}

/// `POST /v1/members/me/businesses`: claims the business the tax office confirms the verified member represents.
pub async fn claim(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<BusinessClaim>,
) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    let claimed = state
        .queries
        .claim_business(
            &state.pool,
            state.registry.as_deref(),
            state.identity.as_deref(),
            state.vault.as_ref(),
            &subject,
            &body,
        )
        .await;
    let outcome = claimed.as_ref().map_or("failed", BusinessClaimed::outcome);
    tracing::info!(outcome, "a business claim");
    match claimed {
        Ok(BusinessClaimed::Joined(membership)) => Json(membership).into_response(),
        Ok(BusinessClaimed::Claimed(state)) => (StatusCode::ACCEPTED, Json(state)).into_response(),
        Ok(BusinessClaimed::NotAMember) => StatusCode::NOT_FOUND.into_response(),
        Ok(BusinessClaimed::NotVerified) => StatusCode::FORBIDDEN.into_response(),
        Ok(BusinessClaimed::TooManyFailures) => StatusCode::TOO_MANY_REQUESTS.into_response(),
        Ok(BusinessClaimed::Unavailable) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        Ok(BusinessClaimed::Refused(refusal)) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "result": refusal.outcome() })),
        )
            .into_response(),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "a business claim failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// `GET /v1/members/me/business-claims`: the caller's newest business claims and what each came to.
pub async fn claims(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    match state.queries.business_claims(&state.pool, &subject).await {
        Ok(Some(claims)) => Json(claims).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the member's business claims read failed"
            );
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// `GET /v1/members/me/businesses`: the businesses the caller represents now.
pub async fn memberships(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    match state.queries.businesses(&state.pool, &subject).await {
        Ok(Some(businesses)) => Json(businesses).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the member's businesses read failed"
            );
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// `GET /v1/businesses/{business_id}/members/{member_id}`: `200` when the member represents the business now, `404`
/// when not.
pub async fn membership(
    State(state): State<AppState>,
    Path((business_id, member_id)): Path<(Uuid, Uuid)>,
) -> Response {
    match state
        .queries
        .business_membership(&state.pool, business_id, member_id)
        .await
    {
        Ok(Some(membership)) => Json(membership).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "a business membership read failed"
            );
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The body of a staff placement in a business (`StaffBusinessPlacement`). No `Debug`: the memo may name a person.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffBusinessPlacement {
    /// The business registration number, ten digits.
    pub business_no: String,
    /// The memo of the documents checked.
    pub evidence: String,
}

/// The body of a staff removal from a business (`StaffBusinessRemoval`). No `Debug`: the memo may name a person.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffBusinessRemoval {
    /// The memo of why, and what was checked.
    pub evidence: String,
}

/// The body of a staff decision on a claim left to them (`StaffBusinessDecision`). No `Debug`: the memo may name a
/// person.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffBusinessDecision {
    /// Whether the claimant joins the business.
    pub approve: bool,
    /// The memo of the documents checked.
    pub evidence: String,
}

/// What a staff decision on a claim left to them came to.
#[derive(Debug)]
pub enum BusinessDecided {
    /// The claimant represents the business now: the membership as it stands.
    Approved(Value),
    /// The claim is refused; the claimant holds no place.
    Rejected,
    /// No claim of that id waits for staff.
    NoRequest,
}

fn ten_digits(business_no: &str) -> bool {
    business_no.len() == 10 && business_no.bytes().all(|b| b.is_ascii_digit())
}

impl Queries {
    /// The businesses `member_id` represents now, or `None` when they are no member now.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn staff_businesses(
        &self,
        pool: &PgPool,
        member_id: Uuid,
    ) -> anyhow::Result<Option<Vec<Value>>> {
        let mut tx = pool.begin().await?;
        if !is_member(&mut tx, member_id).await? {
            return Ok(None);
        }
        let statement = format!(
            "SELECT {} FROM member.business_membership_current s JOIN member.business b USING (business_id) \
             WHERE s.member_id = $1 AND s.active ORDER BY b.business_no",
            business_membership_object("s")
        );
        Ok(Some(
            sqlx::query_scalar(&statement)
                .bind(member_id)
                .fetch_all(&mut *tx)
                .await?,
        ))
    }

    /// `staff` puts `member_id` in the business `business_no` names as its 대표, made on its first member, with the
    /// memo; a place the member already holds adds no version. `None` when they are no member now.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn staff_place_business(
        &self,
        pool: &PgPool,
        staff: &str,
        member_id: Uuid,
        placement: &StaffBusinessPlacement,
    ) -> anyhow::Result<Option<Value>> {
        let memo = evidence(&placement.evidence)
            .ok_or_else(|| anyhow::anyhow!("a placement without its memo"))?;
        let mut tx = pool.begin().await?;
        if !is_member(&mut tx, member_id).await? {
            return Ok(None);
        }
        let business_id = business(&mut tx, placement.business_no.trim()).await?;
        place(&mut tx, business_id, member_id, Some((staff, memo))).await?;
        let statement = format!(
            "SELECT {} FROM member.business_membership_current s JOIN member.business b USING (business_id) \
             WHERE s.business_id = $1 AND s.member_id = $2",
            business_membership_object("s")
        );
        let membership = sqlx::query_scalar(&statement)
            .bind(business_id)
            .bind(member_id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(membership))
    }

    /// The claims left to staff (`represented`, `address_unchecked`) that staff have not decided, of members who have not
    /// left, oldest first: each with its business and the business's representatives now (its address is a person's,
    /// so staff read it on the documents).
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn business_requests(&self, pool: &PgPool) -> anyhow::Result<Vec<Value>> {
        Ok(sqlx::query_scalar(
            "SELECT jsonb_build_object('claim_id', c.claim_id, 'member_id', c.member_id, \
             'business_no', c.business_no, 'trade_name', c.trade_name, \
             'outcome', d.outcome, 'claimed_at', c.recorded_at, 'representatives', \
             coalesce((SELECT jsonb_agg(s.member_id ORDER BY s.member_id) \
                        FROM member.business_membership_current s JOIN member.business b USING (business_id) \
                        WHERE b.business_no = c.business_no AND s.active), '[]'::jsonb)) \
             FROM member.business_claim c JOIN member.business_claim_decision d USING (claim_id) \
             JOIN member.member_current v ON v.member_id = c.member_id AND v.left_at IS NULL \
             WHERE d.outcome IN ('represented', 'address_unchecked') \
               AND NOT EXISTS (SELECT FROM member.business_claim_review r WHERE r.claim_id = c.claim_id) \
             ORDER BY c.recorded_at, c.claim_id LIMIT 200",
        )
        .fetch_all(pool)
        .await?)
    }

    /// `staff` decides the claim `claim_id` left to them, once, with the memo: approved, its member joins the business
    /// beside its representatives (staff take one out on the member's page); refused, they hold no place.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn staff_decide_business_claim(
        &self,
        pool: &PgPool,
        staff: &str,
        claim_id: Uuid,
        decision: &StaffBusinessDecision,
    ) -> anyhow::Result<BusinessDecided> {
        let memo = evidence(&decision.evidence)
            .ok_or_else(|| anyhow::anyhow!("a decision without its memo"))?;
        let mut tx = pool.begin().await?;
        // The claim's row is locked so two staff deciding it at once decide it once.
        let waiting: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT c.member_id, c.business_no FROM member.business_claim c \
             JOIN member.business_claim_decision d USING (claim_id) \
             JOIN member.member_current v ON v.member_id = c.member_id AND v.left_at IS NULL \
             WHERE c.claim_id = $1 AND d.outcome IN ('represented', 'address_unchecked') \
               AND NOT EXISTS (SELECT FROM member.business_claim_review r WHERE r.claim_id = c.claim_id) \
             FOR UPDATE OF c",
        )
        .bind(claim_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((member_id, business_no)) = waiting else {
            return Ok(BusinessDecided::NoRequest);
        };
        sqlx::query(
            "INSERT INTO member.business_claim_review (claim_id, approved, staff_subject, staff_evidence) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(claim_id)
        .bind(decision.approve)
        .bind(staff)
        .bind(memo)
        .execute(&mut *tx)
        .await?;
        if !decision.approve {
            audit(
                &mut tx,
                "business.staff_reject",
                &format!("staff:{staff}"),
                &member_id.to_string(),
                &json!({ "claim_id": claim_id, "evidence": true }),
            )
            .await?;
            tx.commit().await?;
            return Ok(BusinessDecided::Rejected);
        }
        let business_id = business(&mut tx, &business_no).await?;
        place(&mut tx, business_id, member_id, Some((staff, memo))).await?;
        let statement = format!(
            "SELECT {} FROM member.business_membership_current s JOIN member.business b USING (business_id) \
             WHERE s.business_id = $1 AND s.member_id = $2",
            business_membership_object("s")
        );
        let membership = sqlx::query_scalar(&statement)
            .bind(business_id)
            .bind(member_id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(BusinessDecided::Approved(membership))
    }

    /// `staff` takes `member_id` out of `business_id`, with the memo. `false` when they do not represent it now.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn staff_remove_business(
        &self,
        pool: &PgPool,
        staff: &str,
        member_id: Uuid,
        business_id: Uuid,
        memo: &str,
    ) -> anyhow::Result<bool> {
        let memo = evidence(memo).ok_or_else(|| anyhow::anyhow!("a removal without its memo"))?;
        let mut tx = pool.begin().await?;
        let version: Option<i32> = sqlx::query_scalar(
            "SELECT version FROM member.business_membership_current \
             WHERE business_id = $1 AND member_id = $2 AND active",
        )
        .bind(business_id)
        .bind(member_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(version) = version else {
            return Ok(false);
        };
        sqlx::query(
            "INSERT INTO member.business_membership_version \
             (business_id, member_id, version, active, verified_by, staff_subject, staff_evidence) \
             VALUES ($1, $2, $3, false, 'staff', $4, $5)",
        )
        .bind(business_id)
        .bind(member_id)
        .bind(version + 1)
        .bind(staff)
        .bind(memo)
        .execute(&mut *tx)
        .await?;
        audit(
            &mut tx,
            "business.staff_remove",
            &format!("staff:{staff}"),
            &member_id.to_string(),
            &json!({ "business_id": business_id, "version": version + 1, "evidence": true }),
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }
}

/// `GET /v1/staff/members/{member_id}/businesses`: the businesses a member represents.
pub async fn staff_memberships(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<Uuid>,
) -> Response {
    if let Err(refused) = staff_subject(&state, &headers).await {
        return refused.into_response();
    }
    match state.queries.staff_businesses(&state.pool, member_id).await {
        Ok(Some(memberships)) => Json(memberships).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed("member businesses", &error),
    }
}

/// `POST /v1/staff/members/{member_id}/businesses`: staff put the member in a business as its 대표.
pub async fn staff_place(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(member_id): Path<Uuid>,
    Json(placement): Json<StaffBusinessPlacement>,
) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    if !ten_digits(placement.business_no.trim()) || evidence(&placement.evidence).is_none() {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    match state
        .queries
        .staff_place_business(&state.pool, &staff, member_id, &placement)
        .await
    {
        Ok(Some(membership)) => Json(membership).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed("business placement", &error),
    }
}

/// `POST /v1/staff/members/{member_id}/businesses/{business_id}/remove`: staff take the member out of the business.
pub async fn staff_remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((member_id, business_id)): Path<(Uuid, Uuid)>,
    Json(removal): Json<StaffBusinessRemoval>,
) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    if evidence(&removal.evidence).is_none() {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    match state
        .queries
        .staff_remove_business(
            &state.pool,
            &staff,
            member_id,
            business_id,
            &removal.evidence,
        )
        .await
    {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed("business removal", &error),
    }
}

/// `GET /v1/staff/business-requests`: the business claims waiting for staff.
pub async fn staff_requests(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(refused) = staff_subject(&state, &headers).await {
        return refused.into_response();
    }
    match state.queries.business_requests(&state.pool).await {
        Ok(requests) => Json(requests).into_response(),
        Err(error) => failed("business requests", &error),
    }
}

/// `POST /v1/staff/business-requests/{claim_id}/decision`: staff decide a business claim waiting for them.
pub async fn staff_decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(claim_id): Path<Uuid>,
    Json(decision): Json<StaffBusinessDecision>,
) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    if evidence(&decision.evidence).is_none() {
        return StatusCode::UNPROCESSABLE_ENTITY.into_response();
    }
    match state
        .queries
        .staff_decide_business_claim(&state.pool, &staff, claim_id, &decision)
        .await
    {
        Ok(BusinessDecided::Approved(membership)) => Json(membership).into_response(),
        Ok(BusinessDecided::Rejected) => StatusCode::NO_CONTENT.into_response(),
        Ok(BusinessDecided::NoRequest) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed("business decision", &error),
    }
}

/// The `OpenAPI` paths of a member's business.
#[must_use]
// One JSON literal, one path after another.
#[allow(clippy::too_many_lines)]
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let (unsigned, no_member, unavailable) = (unsigned(), no_member(), unavailable());
    let staff_security = json!([{ "staffToken": [] }]);
    let staff_unsigned = json!({ "description": "직원 토큰이 없거나 검증되지 않았다." });
    let staff_forbidden =
        json!({ "description": "직원 토큰에 사무소 확인 역할(x-member.office_staff)이 없다." });
    let staff_unavailable =
        json!({ "description": "직원 토큰 검증이 설정되지 않았거나 서명 키를 읽지 못했다." });
    let Value::Object(paths) = json!({
        "/v1/members/me/businesses": {
            "get": {
                "operationId": "myBusinesses",
                "summary": "부른 회원이 지금 대표로 인증된 사업자들.",
                "security": [{ "memberToken": [] }],
                "responses": {
                    "200": list("지금의 사업자 소속.", "BusinessMembership"),
                    "401": unsigned,
                    "404": no_member,
                    "503": unavailable
                }
            },
            "post": {
                "operationId": "claimBusiness",
                "summary": "사업자 인증 신청: 국세청 진위확인으로 사업자번호·개업일·대표자명(본인인증 실명)·상호·사업장 주소를 모두 맞추고 계속사업자면 신청을 남긴다(202, 확인 중). 주소를 장소로 놓은 뒤 몇 분 안에 대표로 들거나, 중개사무소라 거절되거나, 다른 대표가 있어 직원 확인으로 간다(GET /v1/members/me/business-claims). 이미 대표로 서 있으면 그 소속을 답한다.",
                "security": [{ "memberToken": [] }],
                "requestBody": body("BusinessClaim"),
                "responses": {
                    "200": answer("이미 대표로 서 있는 사업자 소속.", "BusinessMembership"),
                    "202": answer("국세청이 맞다고 한 신청(checking, 또는 다른 대표가 있으면 represented).", "BusinessClaimState"),
                    "401": unsigned,
                    "403": { "description": "본인인증한 회원이 아니다(비교할 본인인증 기록이 없다)." },
                    "404": no_member,
                    "422": { "description": "거절했다(result: invalid 번호·날짜 형식이 틀리거나 상호·주소가 비었거나 김, identity_refused 본인인증 토큰을 받지 않음, identity_mismatch 본인인증이 이 회원의 것이 아님, no_match 국세청 기록과 번호·개업일·대표자명·상호·주소 중 하나가 맞지 않음(등록증에 적힌 그대로 적어야 한다), suspended 휴업, closed 폐업). 하루 실패 수에 센다." },
                    "429": { "description": "지난 하루 거절이 너무 많다(x-member.claims.failures_per_day, 사무소 청구와 함께 센다). 본인인증을 묻지도 않는다." },
                    "503": { "description": "로그인 토큰의 서명 키, 본인인증 기관이나 국세청에 묻지 못했다. 실패로 세지 않는다." }
                }
            }
        },
        "/v1/members/me/business-claims": {
            "get": {
                "operationId": "myBusinessClaims",
                "summary": "부른 회원의 최근 사업자 인증 신청 열 건과 각각의 결과, 새것부터.",
                "security": [{ "memberToken": [] }],
                "responses": {
                    "200": list("신청과 결과.", "BusinessClaimState"),
                    "401": unsigned,
                    "404": no_member,
                    "503": unavailable
                }
            }
        },
        "/v1/staff/members/{member_id}/businesses": {
            "get": {
                "operationId": "staffMemberBusinesses",
                "summary": "회원 하나가 지금 대표로 있는 사업자들.",
                "security": staff_security,
                "parameters": [uuid_parameter("member_id")],
                "responses": {
                    "200": list("사업자 소속들.", "BusinessMembership"),
                    "401": staff_unsigned,
                    "403": staff_forbidden,
                    "404": { "description": "그런 회원이 없거나 탈퇴했다." },
                    "503": staff_unavailable
                }
            },
            "post": {
                "operationId": "staffPlaceInBusiness",
                "summary": "직원이 서류(사업자등록증·대표 신분)를 확인하고 회원을 사업자의 대표로 넣는다(국세청 조회가 안 될 때, 사업자가 없으면 만든다). 근거 메모는 소속 판에 남고, 감사 기록 하나를 쓴다. 이미 대표면 그대로 답한다.",
                "security": staff_security,
                "parameters": [uuid_parameter("member_id")],
                "requestBody": body("StaffBusinessPlacement"),
                "responses": {
                    "200": answer("그 회원의 그 사업자 소속.", "BusinessMembership"),
                    "401": staff_unsigned,
                    "403": staff_forbidden,
                    "404": { "description": "그런 회원이 없거나 탈퇴했다." },
                    "422": { "description": "사업자번호나 근거를 받지 않는다." },
                    "503": staff_unavailable
                }
            }
        },
        "/v1/staff/members/{member_id}/businesses/{business_id}/remove": {
            "post": {
                "operationId": "staffRemoveFromBusiness",
                "summary": "직원이 서류를 확인하고 회원을 사업자의 대표에서 뺀다. 근거 메모는 소속 판에 남고, 감사 기록 하나를 쓴다.",
                "security": staff_security,
                "parameters": [uuid_parameter("member_id"), uuid_parameter("business_id")],
                "requestBody": body("StaffBusinessRemoval"),
                "responses": {
                    "204": { "description": "뺐다." },
                    "401": staff_unsigned,
                    "403": staff_forbidden,
                    "404": { "description": "그 회원은 이 사업자의 대표가 아니다." },
                    "422": { "description": "근거가 비었거나 너무 길다." },
                    "503": staff_unavailable
                }
            }
        },
        "/v1/staff/business-requests": {
            "get": {
                "operationId": "staffBusinessRequests",
                "summary": "직원 확인을 기다리는 사업자 인증 신청들(represented 다른 회원이 이미 대표, address_unchecked 주소를 못 맞췄는데 중개사무소 신호가 있음), 오래된 것부터.",
                "security": staff_security,
                "responses": {
                    "200": list("기다리는 신청들.", "BusinessRequest"),
                    "401": staff_unsigned,
                    "403": staff_forbidden,
                    "503": staff_unavailable
                }
            }
        },
        "/v1/staff/business-requests/{claim_id}/decision": {
            "post": {
                "operationId": "staffDecideBusinessRequest",
                "summary": "직원이 서류를 확인하고 기다리는 사업자 인증 신청을 한 번 받거나 거절한다. 받으면 그 회원이 대표로 들고(원래 대표는 그대로, 빼려면 그 회원 화면에서 뺀다), 거절하면 아무 자리도 없다. 근거 메모가 남고, 감사 기록 하나를 쓴다.",
                "security": staff_security,
                "parameters": [uuid_parameter("claim_id")],
                "requestBody": body("StaffBusinessDecision"),
                "responses": {
                    "200": answer("받았다: 그 회원의 그 사업자 소속.", "BusinessMembership"),
                    "204": { "description": "거절했다." },
                    "401": staff_unsigned,
                    "403": staff_forbidden,
                    "404": { "description": "그 신청은 직원 확인을 기다리고 있지 않다." },
                    "422": { "description": "근거가 비었거나 너무 길다." },
                    "503": staff_unavailable
                }
            }
        },
        "/v1/businesses/{business_id}/members/{member_id}": {
            "get": {
                "operationId": "businessMembership",
                "summary": "그 회원이 지금 그 사업자의 대표로 인증돼 있으면 그 소속(매물 서비스가 직거래 매물을 쓸 수 있는지 본다).",
                "parameters": [uuid_parameter("business_id"), uuid_parameter("member_id")],
                "responses": {
                    "200": answer("지금의 사업자 소속.", "BusinessMembership"),
                    "404": { "description": "그 사업자의 대표가 아니다." }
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
    use super::*;

    #[test]
    fn an_answer_is_read_as_the_tax_office_documents_it() {
        let open = json!({ "status_code": "OK", "data": [{ "valid": "01", "status": { "b_stt_cd": "01" } }] });
        assert_eq!(registered(&open).ok(), Some(Registered::Open));
        let closed = json!({ "status_code": "OK", "data": [{ "valid": "01", "status": { "b_stt_cd": "03" } }] });
        assert_eq!(registered(&closed).ok(), Some(Registered::Closed));
        let suspended = json!({ "status_code": "OK", "data": [{ "valid": "01", "status": { "b_stt_cd": "02" } }] });
        assert_eq!(registered(&suspended).ok(), Some(Registered::Suspended));
        let no_match = json!({ "status_code": "OK", "data": [{ "valid": "02", "valid_msg": "확인할 수 없습니다." }] });
        assert_eq!(registered(&no_match).ok(), Some(Registered::NoMatch));
        // What it does not document is no refusal: the claim is unavailable and not counted.
        assert!(registered(&json!({ "status_code": "BAD_JSON_REQUEST" })).is_err());
        assert!(registered(&json!({ "status_code": "OK", "data": [] })).is_err());
        let status = |code: &str| json!({ "status_code": "OK", "data": [{ "b_no": "9999900001", "b_stt_cd": code }] });
        let standing = |answer: &Value| {
            standings(answer)
                .ok()
                .and_then(|mut found| found.remove("9999900001"))
        };
        assert_eq!(standing(&status("01")), Some(Registered::Open));
        assert_eq!(standing(&status("02")), Some(Registered::Suspended));
        assert_eq!(standing(&status("03")), Some(Registered::Closed));
        assert_eq!(standing(&status("")), Some(Registered::NoMatch));
        assert!(standings(&status("09")).is_err());
        assert!(
            standings(&json!({ "status_code": "OK", "data": [{ "b_stt_cd": "01" }] })).is_err()
        );
        // A batch answers each number by its own; one left out is not in the map.
        let batch = json!({ "status_code": "OK", "data": [
            { "b_no": "9999900001", "b_stt_cd": "03" }, { "b_no": "9999900002", "b_stt_cd": "02" } ] });
        let found = standings(&batch).ok();
        assert_eq!(found.as_ref().map(BTreeMap::len), Some(2));
        assert_eq!(
            found.and_then(|mut found| found.remove("9999900002")),
            Some(Registered::Suspended)
        );
        assert_eq!(
            standings(&json!({ "status_code": "OK", "data": [] }))
                .ok()
                .map(|found| found.len()),
            Some(0)
        );
        let unknown = json!({ "status_code": "OK", "data": [{ "valid": "01", "status": { "b_stt_cd": "" } }] });
        assert!(registered(&unknown).is_err());
    }
}
