//! A member's business, for the business owner who lists their own property without a broker.
//!
//! A claim is the National Tax Service's 진위확인 of the business number, the opening date, the 대표's name, the trade
//! name and the address together: the name is the one the member's identity verification (본인인증) gave, kept as its
//! keyed hash alone, and the business must be open. A confirmed claim waits, kept with the business's facts, until the lane
//! `business_claim_place` places its address; then [`Queries::decide_placed_claims`] refuses a broker office's
//! (`x-member.broker_office`) and puts the member in the others, taking the business over from whoever held it (one
//! person a business, owner 2026-12-02). Refused claims count against the member's day with an office claim's (`x-member.claims`).

use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use anyhow::{anyhow, Context as _};
use axum::{extract::State, http::StatusCode};
use catalog_domain::real_estate_broker::unit_key;
use chrono::NaiveDate;
use outbound_http_infrastructure::{record_response, ProviderRate};
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{Caller, Json, Member, Path, Problem, Staff};
use sqlx::PgPool;
use tokio::time::Instant;
use uuid::Uuid;

use crate::identity::{name_is, NameIs};
use crate::staff::{evidence, is_member, looked};
use crate::vault::Vault;
use crate::{audit, contract, refusal::Reason, Answer, AppState, Queries};

mod compare;
use compare::{bears_out, compare, kind, whose, Compared, Whose};

/// The body of a business claim (`BusinessClaim` of the contract). No `Debug`: it holds a person's name.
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
    /// The 주업태 as the certificate writes it, or empty.
    #[serde(default)]
    pub main_sector: String,
    /// The 주종목 as the certificate writes it, or empty.
    #[serde(default)]
    pub main_item: String,
    /// The 대표's name as the certificate writes it: the member's own, unless an agent claims.
    pub representative_name: String,
    /// A company agent's claim (회사 담당자, not its 대표): the documents staff check; none when the member is the 대표.
    #[serde(default)]
    pub agent: Option<Agent>,
    /// A corporation's registration number (법인등록번호), thirteen digits, `-` allowed; none for a sole proprietor.
    /// The tax office confirms it, and staff compare it with a direct listing's title deed.
    #[serde(default)]
    pub corp_no: Option<String>,
    /// The member's uploaded certificate the fields were filled from; none when they were written by hand.
    #[serde(default)]
    pub certificate_id: Option<Uuid>,
}

/// A company agent's side of a business claim (`BusinessAgent` of the contract): the tax office is asked with the
/// 대표's name, and staff check the documents (verification brief 12.0z).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    /// The member's uploaded power of attorney (위임장).
    pub power_of_attorney: Uuid,
    /// The member's uploaded seal certificate of the 대표 (인감증명서).
    pub seal_certificate: Uuid,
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
#[derive(Clone, Copy)]
pub struct Asked<'a> {
    /// The business number, ten digits.
    pub business_no: &'a str,
    /// The opening date.
    pub start_date: NaiveDate,
    /// The 대표's name.
    pub name: &'a str,
    /// The trade name, or empty: not compared.
    pub trade_name: &'a str,
    /// The address, or empty: not compared.
    pub address: &'a str,
    /// The 주업태, or empty: not compared.
    pub sector: &'a str,
    /// The 주종목, or empty: not compared.
    pub item: &'a str,
    /// The 법인등록번호, or empty: not compared.
    pub corp_no: &'a str,
}

/// The tax office's record of businesses.
#[async_trait::async_trait]
pub trait BusinessRegistry: Send + Sync {
    /// Whether the record holds the business `asked` names, every value matching, and its standing.
    ///
    /// # Errors
    /// The record could not be asked, or answered what it does not document.
    async fn validate(&self, asked: &Asked<'_>) -> anyhow::Result<Registered>;

    /// [`Self::validate`] of each of `rows`, in their order, by one call where the record takes many.
    ///
    /// # Errors
    /// The record could not be asked, or answered what it does not document.
    async fn validate_each(&self, rows: &[Asked<'_>]) -> anyhow::Result<Vec<Registered>> {
        let mut found = Vec::with_capacity(rows.len());
        for asked in rows {
            found.push(self.validate(asked).await?);
        }
        Ok(found)
    }
}

/// The National Tax Service's 진위확인 (`api.odcloud.kr nts-businessman/v1/validate`). What a member waits for is asked at
/// once; a run nobody waits on keeps to the pace the tax office answers at.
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
    /// Posts `body` to the operation at `url` and reads its JSON answer, waited for at most `within`.
    async fn ask(&self, url: &str, body: &Value, within: Duration) -> anyhow::Result<Value> {
        let sent = self
            .client
            .post(url)
            .timeout(within)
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
        let body = json!({ "businesses": [row(asked)] });
        registered(&self.ask(&self.url, &body, ANSWER_WITHIN).await?)
    }

    async fn validate_each(&self, rows: &[Asked<'_>]) -> anyhow::Result<Vec<Registered>> {
        let sent: Vec<Value> = rows.iter().map(row).collect();
        // A member does not wait past ANSWER_WITHIN.
        let body = json!({ "businesses": sent });
        registered_each(&self.ask(&self.url, &body, ANSWER_WITHIN).await?, &sent)
    }
}

/// The values of one row that the tax office echoes under `request_param`.
const ROW: [&str; 8] = [
    "b_no", "start_dt", "p_nm", "b_nm", "b_adr", "b_sector", "b_type", "corp_no",
];

/// One row of the validate operation, an empty optional value not compared (v1.1.0's notes).
///
/// `p_nm2` stays out: it is a foreign 대표's Korean name, never a second 대표's.
fn row(asked: &Asked<'_>) -> Value {
    json!({
        "b_no": asked.business_no,
        "start_dt": asked.start_date.format("%Y%m%d").to_string(),
        "p_nm": asked.name,
        "b_nm": asked.trade_name,
        "b_adr": asked.address,
        "b_sector": asked.sector,
        "b_type": asked.item,
        "corp_no": asked.corp_no,
    })
}

/// The standing an answer gives each row of `sent`, told apart by the row it echoes: the spec promises no order.
fn registered_each(answer: &Value, sent: &[Value]) -> anyhow::Result<Vec<Registered>> {
    anyhow::ensure!(
        answer["status_code"] == "OK",
        "the tax office answered status_code {}",
        answer["status_code"]
    );
    let answered = answer["data"].as_array().map_or(&[][..], Vec::as_slice);
    let said = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().trim().to_owned();
    sent.iter()
        .map(|row| {
            let business = answered
                .iter()
                .find(|business| {
                    ROW.iter()
                        .all(|key| said(&business["request_param"], key) == said(row, key))
                })
                .context("the tax office answered nothing of a row asked")?;
            standing_of(business)
        })
        .collect()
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

    /// [`Self::status`] for a member who waits on it (their listing): asked within [`LISTING_WAITS_WITHIN`], else an
    /// error the caller answers from the standing last kept.
    ///
    /// # Errors
    /// The record could not be asked in time, or answered what it does not document.
    async fn status_now(&self, business_no: &str) -> anyhow::Result<Registered> {
        self.status(business_no).await
    }
}

/// The longest a member's listing waits for the tax office's standing of its business: past it the listing goes on the
/// standing last kept.
const LISTING_WAITS_WITHIN: Duration = Duration::from_millis(1500);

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
        // No fixed spacing: the provider's slow-down signals set the pace.
        if !self
            .rate
            .acquire_by(Instant::now() + RUN_WAITS_WITHIN)
            .await
        {
            anyhow::bail!("the tax office asked to slow down");
        }
        let body = json!({ "b_no": numbers });
        standings(&self.ask(NTS_STATUS_URL, &body, ANSWER_WITHIN).await?)
    }

    async fn status_now(&self, business_no: &str) -> anyhow::Result<Registered> {
        let body = json!({ "b_no": [business_no] });
        standings(
            &self
                .ask(NTS_STATUS_URL, &body, LISTING_WAITS_WITHIN)
                .await?,
        )?
        .remove(business_no)
        .context("the tax office answered nothing of the number")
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
    standing_of(&answer["data"][0])
}

/// The standing one business of the validate operation's answer has, or why it is not one it documents.
fn standing_of(business: &Value) -> anyhow::Result<Registered> {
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
    /// The 대표's name, no agent claiming, is not the one the member's identity verification gave.
    NameMismatch,
    /// The record does not hold that number with that opening date, name, trade name and address: the claim's fields
    /// that differ, when it could tell.
    NoMatch(Vec<&'static str>),
    /// The certificate the claim came with is another number's.
    AnotherCertificate,
    /// The business is suspended.
    Suspended,
    /// The business is closed.
    Closed,
    /// The member belongs to an office: an office's people and a business's are never the same (owner 2026-12-02).
    InOffice,
}

impl BusinessRefusal {
    /// The refusal's name, what an answer and a log may say.
    #[must_use]
    pub const fn outcome(&self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::NameMismatch => "name_mismatch",
            Self::NoMatch(_) => "no_match",
            Self::AnotherCertificate => "another_certificate",
            Self::Suspended => "suspended",
            Self::Closed => "closed",
            Self::InOffice => "in_office",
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
    /// No verified name of the member is on record to compare with (an agent: no verification): they verify first.
    NotVerified,
    /// Not answered now: refused too often in the last day, or another claim of theirs is being answered.
    NotNow(Reason),
    /// The tax office could not answer.
    Unavailable,
    /// Refused, and counted.
    Refused(BusinessRefusal),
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
    /// Claims the business `claim` names for the member `zitadel_sub`: its 대표's name must be the member's own as their
    /// identity verification gave it, unless an agent claims, and the tax office must hold the business with that
    /// 대표 and the claim's trade name and address, open. A business the member represents already answers its
    /// membership; a confirmed claim is kept, checking, until its address is placed.
    ///
    /// # Errors
    /// The store cannot be read or written, or the vault cannot make the name's hash.
    // One claim's steps in order: splitting them would only pass their state around.
    #[allow(clippy::too_many_lines)]
    pub async fn claim_business(
        &self,
        pool: &PgPool,
        registry: Option<&dyn BusinessRegistry>,
        vault: &dyn Vault,
        zitadel_sub: &str,
        claim: &BusinessClaim,
    ) -> anyhow::Result<BusinessClaimed> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(BusinessClaimed::NotAMember);
        };
        let _answering = match self.may_claim(pool, member_id).await? {
            Ok(answering) => answering,
            Err(reason) => return Ok(BusinessClaimed::NotNow(reason)),
        };
        let in_office: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM member.brokerage_membership_current WHERE member_id = $1 AND active)",
        )
        .bind(member_id)
        .fetch_one(pool)
        .await?;
        if in_office {
            return refuse(pool, member_id, BusinessRefusal::InOffice).await;
        }
        let Some(registry) = registry else {
            return Ok(BusinessClaimed::Unavailable);
        };
        let business_no = claim.business_no.trim();
        // ㈜ is one letter the tax office's notes do not name; (주) is.
        let trade_name = &*claim.trade_name.trim().replace('㈜', "(주)");
        let address = claim.address.trim();
        let (sector, item) = (claim.main_sector.trim(), claim.main_item.trim());
        let agent = claim.agent.as_ref();
        let representative = claim.representative_name.trim();
        let corp_no: Option<String> = claim
            .corp_no
            .as_deref()
            .map(|written| {
                written
                    .chars()
                    .filter(|c| *c != '-' && !c.is_whitespace())
                    .collect()
            })
            .filter(|digits: &String| !digits.is_empty());
        let (true, true, true, true, true, true, Ok(start_date)) = (
            corp_no.as_deref().is_none_or(|digits| {
                digits.len() == 13 && digits.bytes().all(|b| b.is_ascii_digit())
            }),
            ten_digits(business_no),
            (1..=200).contains(&trade_name.chars().count()),
            (1..=300).contains(&address.chars().count()),
            sector.chars().count() <= 100 && item.chars().count() <= 100,
            (1..=50).contains(&representative.chars().count()),
            NaiveDate::parse_from_str(claim.start_date.trim(), "%Y-%m-%d"),
        ) else {
            return refuse(pool, member_id, BusinessRefusal::Invalid).await;
        };
        // Staff compare a direct listing's title deed's owners with it too: the hash is kept, never the name.
        let representative_hash = crate::title_deed::name_hash(vault, representative).await?;
        match name_is(pool, member_id, &representative_hash).await? {
            NameIs::Theirs => {}
            // The 대표 an agent names is another person; staff check the papers.
            NameIs::Another | NameIs::Unknown if agent.is_some() => {}
            NameIs::Another => return refuse(pool, member_id, BusinessRefusal::NameMismatch).await,
            NameIs::Unknown | NameIs::Unverified => return Ok(BusinessClaimed::NotVerified),
        }
        if let Some(agent) = agent {
            // Both documents the member's own, each of its kind.
            let theirs: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM member.broker_document WHERE member_id = $1 AND \
                 ((document_id = $2 AND document_type = 'power_of_attorney') \
                  OR (document_id = $3 AND document_type = 'seal_certificate'))",
            )
            .bind(member_id)
            .bind(agent.power_of_attorney)
            .bind(agent.seal_certificate)
            .fetch_one(pool)
            .await?;
            if theirs != 2 {
                return refuse(pool, member_id, BusinessRefusal::Invalid).await;
            }
        }
        // What the member's certificate said when they uploaded it (CertificateEvidence).
        let mut certificate: Option<Value> = None;
        if let Some(certificate_id) = claim.certificate_id {
            certificate = sqlx::query_scalar(
                "SELECT evidence FROM member.business_certificate WHERE certificate_id = $1 AND member_id = $2",
            )
            .bind(certificate_id)
            .bind(member_id)
            .fetch_optional(pool)
            .await?;
            if certificate.is_none() {
                return refuse(pool, member_id, BusinessRefusal::Invalid).await;
            }
        }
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
        let asked = Asked {
            business_no,
            start_date,
            name: representative,
            trade_name,
            address,
            sector,
            item,
            corp_no: corp_no.as_deref().unwrap_or_default(),
        };
        let floor = self.certificate_confidence_floor;
        let certificate =
            certificate.map(|evidence| (whose(&evidence, business_no, floor), evidence));
        // What the tax office did not confirm, and whether the certificate says it: it stands for those fields.
        let (mut unconfirmed, mut unread) = (Vec::new(), false);
        // Kept as the tax office matched them.
        let (standing, trade_name, address, kinds) = match compare(registry, &asked).await {
            Ok(Compared::Holds {
                standing,
                trade_name,
                address,
                kinds,
            }) => (standing, trade_name, address, kinds),
            // The number, the opening date and the 대표 are the tax office's word.
            Ok(Compared::Differs { fields, standing }) => match (standing, &certificate) {
                (Some(_), Some((Whose::Another, _))) => {
                    return refuse(pool, member_id, BusinessRefusal::AnotherCertificate).await;
                }
                (Some(standing), Some((whose, evidence))) => {
                    unread = *whose == Whose::Unread || !bears_out(evidence, &asked, &fields);
                    unconfirmed = fields;
                    (standing, trade_name.to_owned(), address.to_owned(), false)
                }
                _ => return refuse(pool, member_id, BusinessRefusal::NoMatch(fields)).await,
            },
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "the tax office could not be asked"
                );
                return Ok(BusinessClaimed::Unavailable);
            }
        };
        match standing {
            Registered::Open => {}
            Registered::Suspended => {
                return refuse(pool, member_id, BusinessRefusal::Suspended).await;
            }
            // `compare` answers no NoMatch as a standing.
            Registered::Closed | Registered::NoMatch => {
                return refuse(pool, member_id, BusinessRefusal::Closed).await;
            }
        }
        // 업태·종목 say whether it is a broker office's: the tax office's, else what its own certificate says.
        let (sector, item) = match &certificate {
            _ if kinds => (Some(sector), Some(item)),
            Some((Whose::Theirs, evidence)) => (kind(evidence, "sectors"), kind(evidence, "items")),
            _ => (None, None),
        };
        if !kinds {
            unconfirmed.extend(sector.map(|_| "sectors"));
            unconfirmed.extend(item.map(|_| "items"));
        }
        // The roster offices whose 대표 is this person: all that is kept of the name (x-member.broker_office).
        let named_offices: Vec<String> = sqlx::query_scalar(
            "SELECT sigungu_code || ':' || registration_no FROM member.real_estate_broker_office \
             WHERE retired_by_load_id IS NULL AND $1 = ANY (regexp_split_to_array( \
                   regexp_replace(coalesce(representative_name, ''), '\\s', '', 'g'), '[,·/]'))",
        )
        .bind(crate::title_deed::compact(representative))
        .fetch_all(pool)
        .await?;
        let claim_id = Uuid::now_v7();
        let mut tx = pool.begin().await?;
        sqlx::query(
            "INSERT INTO member.business_claim \
             (claim_id, member_id, business_no, start_date, trade_name, address, address_unit, named_offices, \
              main_sector, main_item, power_of_attorney, seal_certificate, representative_hash, corp_no, \
              certificate_id, unconfirmed, certificate_unread) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
        )
        .bind(claim_id)
        .bind(member_id)
        .bind(business_no)
        .bind(start_date)
        .bind(trade_name)
        .bind(&address)
        .bind(unit_key(&address))
        .bind(&named_offices)
        .bind(sector.filter(|sector| !sector.is_empty()))
        .bind(item.filter(|item| !item.is_empty()))
        .bind(agent.map(|agent| agent.power_of_attorney))
        .bind(agent.map(|agent| agent.seal_certificate))
        .bind(representative_hash)
        .bind(&corp_no)
        .bind(claim.certificate_id)
        .bind(&unconfirmed)
        .bind(unread)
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

    /// Lets the member's claim be answered, held while it is, or says why not now: their claims were refused
    /// `x-member.claims.failures_per_day` times in the last day, office and business claims together, or another of
    /// theirs is being answered. One at a time, since claims sent together would all pass the count before any of them
    /// is counted.
    pub(crate) async fn may_claim(
        &self,
        pool: &PgPool,
        member_id: Uuid,
    ) -> sqlx::Result<Result<Answering<'_>, Reason>> {
        // shortcut: held in this process, so each copy of the service lets one through; a row in the store is the
        // upgrade once more than a few copies run.
        if !self
            .answering
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(member_id)
        {
            return Ok(Err(Reason::StillAnswering));
        }
        let answering = Answering {
            members: &self.answering,
            member_id,
        };
        let failures: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM member.brokerage_claim_failure \
             WHERE member_id = $1 AND failed_at > now() - interval '1 day'",
        )
        .bind(member_id)
        .fetch_one(pool)
        .await?;
        Ok(if failures < self.claim_failures_per_day {
            Ok(answering)
        } else {
            Err(Reason::TooManyFailures)
        })
    }
}

/// A member's claim being answered; dropped, their next may be.
pub(crate) struct Answering<'a> {
    members: &'a Mutex<HashSet<Uuid>>,
    member_id: Uuid,
}

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        self.members
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.member_id);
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
/// record (`staff` none), or by the staff member `(subject, memo)` on the documents they checked. A claim's member
/// (`takes_over`) takes the business over: every other member holding it leaves, and is told; staff putting a member
/// in by hand let only the old Gongzzang's import's 대표 go. Whether a version was added.
pub(crate) async fn place(
    tx: &mut sqlx::PgConnection,
    business_id: Uuid,
    member_id: Uuid,
    staff: Option<(&str, &str)>,
    takes_over: bool,
) -> anyhow::Result<bool> {
    // One placement per business at a time: two 대표 deciding together would otherwise both stay. No row lock: that
    // needs the UPDATE right, and the service only appends.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('business:' || $1::text, 0))")
        .bind(business_id)
        .execute(&mut *tx)
        .await?;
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
    // A business is one person's (owner 2026-12-02): a claim's 대표 (number, opening date and verified name all
    // matched) or agent takes it from whoever holds it. Staff put a member in by hand beside the others; the old
    // Gongzzang's import's 대표, placed without the opening date, gives way to either.
    let others: Vec<(Uuid, i32, String)> = sqlx::query_as(
        "SELECT member_id, version, verified_by FROM member.business_membership_current \
         WHERE business_id = $1 AND member_id <> $2 AND active AND ($3 OR verified_by = 'gongzzang-import')",
    )
    .bind(business_id)
    .bind(member_id)
    .bind(takes_over)
    .fetch_all(&mut *tx)
    .await?;
    for (other, version, held_by) in others {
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
        let action = if held_by == "gongzzang-import" {
            "business.import_superseded"
        } else {
            "business.taken_over"
        };
        audit(
            &mut *tx,
            action,
            &actor,
            &other.to_string(),
            &json!({ "business_id": business_id, "version": version + 1, "by": member_id }),
        )
        .await?;
        sqlx::query(
            "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
             VALUES ($1, $2, 'business_taken_over', 'business', $3, jsonb_build_object('verified_by', $4::text))",
        )
        .bind(Uuid::now_v7())
        .bind(other)
        .bind(business_id.to_string())
        .bind(if staff.is_some() { "staff" } else { "nts" })
        .execute(&mut *tx)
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

/// Whether a member other than `member_id` represents the business `business_no` now, the old Gongzzang's import's
/// 대표 aside: an imported certificate's reading then raises no one (a claim takes the business over instead,
/// `place`).
pub(crate) async fn represented_by_another(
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
    // The fields' names alone, never a value.
    let fields = match &refusal {
        BusinessRefusal::NoMatch(fields) => fields.as_slice(),
        _ => &[],
    };
    tracing::info!(
        %member_id,
        outcome = refusal.outcome(),
        fields = fields.join(","),
        "a business claim was refused"
    );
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
        &json!({ "outcome": refusal.outcome(), "fields": fields }),
    )
    .await?;
    tx.commit().await?;
    Ok(BusinessClaimed::Refused(refusal))
}

/// 사업자 인증 신청: 국세청 진위확인으로 사업자번호·개업일·대표자명(대표 본인이면 가입 때 본인인증한 이름과 같아야 한다)·상호·사업장 주소를 모두 맞추고(상호·주소·법인등록번호가 다르면 함께 낸 등록증이 근거가 된다) 계속사업자면 신청을 남긴다(202, 확인 중). 주소를 장소로 놓은 뒤 몇 분 안에 대표로 들거나, 중개사무소라 거절되거나, 다른 대표가 있어 직원 확인으로 간다(GET /v1/members/me/business-claims). 이미 대표로 서 있으면 그 소속을 답한다.
#[utoipa::path(
    post,
    path = "/v1/members/me/businesses",
    operation_id = "claimBusiness",
    request_body = contract::BusinessClaim,
    responses(
        (status = 200, description = "이미 대표로 서 있는 사업자 소속.", body = contract::BusinessMembership),
        (status = 202, description = "받은 신청(checking).", body = contract::BusinessClaimState),
        (status = 403, description = "code not_verified: 견줄 본인인증한 이름이 없다(담당자의 신청은 본인인증 기록이 없다). 본인인증을 하고 다시 한다."),
        (status = 422, description = "거절했다(code: invalid 번호·날짜 형식이 틀리거나 상호·주소·대표자명이 비었거나 김, name_mismatch 적은 대표자명이 본인인증한 이름과 다름(개명했으면 본인인증을 다시 한다), no_match 국세청 기록과 맞지 않음(등록증에 적힌 그대로 적어야 한다). 다른 칸의 이름이 violations 의 field 에 온다: 번호·개업일·대표자명은 셋 가운데 하나라는 것까지만 알아 셋이 함께 오고, 상호·주소·법인등록번호는 다른 것만 온다(등록증을 함께 내면 셋이 맞을 때 이것들로는 거절하지 않는다), another_certificate 함께 낸 등록증의 번호가 적은 번호와 다름, suspended 휴업, closed 폐업, in_office 중개사무소에 소속된 회원). 하루 실패 수에 센다."),
        (status = 429, description = "code still_answering: 이 회원의 다른 신청에 답하는 중이다. code too_many_failures: 지난 하루 거절이 너무 많다(x-member.claims.failures_per_day, 사무소 청구와 함께 센다). 국세청에 묻지도 않는다."),
    )
)]
pub(crate) async fn claim(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Json(body): Json<BusinessClaim>,
) -> Answer<(StatusCode, Json<Value>)> {
    let claimed = state
        .queries
        .claim_business(
            &state.pool,
            state.registry.as_deref(),
            state.vault.as_ref(),
            &caller.subject,
            &body,
        )
        .await?;
    match claimed {
        BusinessClaimed::Joined(membership) => Ok((StatusCode::OK, Json(membership))),
        BusinessClaimed::Claimed(claim) => Ok((StatusCode::ACCEPTED, Json(claim))),
        BusinessClaimed::NotAMember => Err(Reason::NoSuchMember.into()),
        BusinessClaimed::NotVerified => Err(Reason::NotVerified.into()),
        BusinessClaimed::NotNow(reason) => Err(reason.into()),
        BusinessClaimed::Unavailable => Err(Problem::unavailable(anyhow!(
            "the tax office could not be asked"
        ))),
        BusinessClaimed::Refused(refusal) => Err(refusal.into()),
    }
}

/// 부른 회원의 최근 사업자 인증 신청 열 건과 각각의 결과, 새것부터.
#[utoipa::path(
    get,
    path = "/v1/members/me/business-claims",
    operation_id = "myBusinessClaims",
    responses(
        (status = 200, description = "신청과 결과.", body = [contract::BusinessClaimState]),
    )
)]
pub(crate) async fn claims(State(state): State<AppState>, caller: Caller<Member>) -> Answer {
    let claims = state
        .queries
        .business_claims(&state.pool, &caller.subject)
        .await?;
    Ok(Json(json!(claims.ok_or(Reason::NoSuchMember)?)))
}

/// 부른 회원이 지금 대표로 인증된 사업자들.
#[utoipa::path(
    get,
    path = "/v1/members/me/businesses",
    operation_id = "myBusinesses",
    responses(
        (status = 200, description = "지금의 사업자 소속.", body = [contract::BusinessMembership]),
    )
)]
pub(crate) async fn memberships(State(state): State<AppState>, caller: Caller<Member>) -> Answer {
    let held = state
        .queries
        .businesses(&state.pool, &caller.subject)
        .await?;
    Ok(Json(json!(held.ok_or(Reason::NoSuchMember)?)))
}

/// 회원이 지금 그 사업자의 대표인지.
#[utoipa::path(
    get,
    path = "/v1/businesses/{business_id}/members/{member_id}",
    operation_id = "businessMembership",
    responses(
        (status = 200, description = "지금의 사업자 소속.", body = contract::BusinessMembership),
        (status = 404, description = "그 회원은 그 사업자의 대표가 아니다."),
    )
)]
pub(crate) async fn membership(
    State(state): State<AppState>,
    Path((business_id, member_id)): Path<(Uuid, Uuid)>,
) -> Answer {
    let membership = state
        .queries
        .business_membership(&state.pool, business_id, member_id)
        .await?;
    Ok(Json(membership.ok_or(Reason::NoSuchMembership)?))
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
        place(&mut tx, business_id, member_id, Some((staff, memo)), false).await?;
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

/// 회원 하나가 지금 대표로 있는 사업자들.
#[utoipa::path(
    get,
    path = "/v1/staff/members/{member_id}/businesses",
    operation_id = "staffMemberBusinesses",
    responses(
        (status = 200, description = "사업자 소속들.", body = [contract::BusinessMembership]),
        (status = 404, description = "그런 회원이 없거나 탈퇴했다."),
    )
)]
pub(crate) async fn staff_memberships(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(member_id): Path<Uuid>,
) -> Answer<Json<Vec<Value>>> {
    let held = state
        .queries
        .staff_businesses(&state.pool, member_id)
        .await?
        .ok_or(Reason::NoSuchMember)?;
    let seen = json!({ "seen": "businesses" });
    let member = member_id.to_string();
    let staff = &caller.staff_id;
    looked(&state.pool, staff, "staff.member_read", &member, &seen).await?;
    Ok(Json(held))
}

/// 직원이 서류(사업자등록증·대표 신분)를 확인하고 회원을 사업자의 대표로 넣는다(국세청 조회가 안 될 때, 사업자가 없으면 만든다). 근거 메모는 소속 판에 남고, 감사 기록 하나를 쓴다. 이미 대표면 그대로 답한다.
#[utoipa::path(
    post,
    path = "/v1/staff/members/{member_id}/businesses",
    operation_id = "staffPlaceInBusiness",
    request_body = contract::StaffBusinessPlacement,
    responses(
        (status = 200, description = "그 회원의 그 사업자 소속.", body = contract::BusinessMembership),
        (status = 404, description = "그런 회원이 없거나 탈퇴했다."),
        (status = 422, description = "사업자번호나 근거를 받지 않는다."),
    )
)]
pub(crate) async fn staff_place(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(member_id): Path<Uuid>,
    Json(placement): Json<StaffBusinessPlacement>,
) -> Answer {
    if evidence(&placement.evidence).is_none() {
        return Err(Reason::EvidenceInvalid.into());
    }
    if !ten_digits(placement.business_no.trim()) {
        return Err(Reason::PlacementInvalid.into());
    }
    let membership = state
        .queries
        .staff_place_business(&state.pool, &caller.staff_id, member_id, &placement)
        .await?;
    Ok(Json(membership.ok_or(Reason::NoSuchMember)?))
}

/// 직원이 서류를 확인하고 회원을 사업자의 대표에서 뺀다. 근거 메모는 소속 판에 남고, 감사 기록 하나를 쓴다.
#[utoipa::path(
    post,
    path = "/v1/staff/members/{member_id}/businesses/{business_id}/remove",
    operation_id = "staffRemoveFromBusiness",
    request_body = contract::StaffBusinessRemoval,
    responses(
        (status = 204, description = "뺐다."),
        (status = 404, description = "그 회원은 이 사업자의 대표가 아니다."),
        (status = 422, description = "근거가 비었거나 너무 길다."),
    )
)]
pub(crate) async fn staff_remove(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path((member_id, business_id)): Path<(Uuid, Uuid)>,
    Json(removal): Json<StaffBusinessRemoval>,
) -> Answer<StatusCode> {
    let memo = evidence(&removal.evidence).ok_or(Reason::EvidenceInvalid)?;
    let removed = state
        .queries
        .staff_remove_business(&state.pool, &caller.staff_id, member_id, business_id, memo)
        .await?;
    if removed {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Reason::NoSuchMembership.into())
    }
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

    /// Every field the tax office answered on 2026-12-21 (one live call each, a public company's number), the numbers
    /// and the name made synthetic: the reading holds for the whole answer, not only the fields it reads.
    #[test]
    fn the_tax_offices_whole_answers_are_read() {
        let open = json!({
            "b_no": "9999900001", "b_stt": "계속사업자", "b_stt_cd": "01", "tax_type": "부가가치세 일반과세자",
            "tax_type_cd": "01", "end_dt": "", "utcc_yn": "N", "tax_type_change_dt": "", "invoice_apply_dt": "",
            "rbf_tax_type": "해당없음", "rbf_tax_type_cd": "99"
        });
        let status = json!({ "request_cnt": 2, "match_cnt": 1, "status_code": "OK", "data": [open, {
            "b_no": "9999900002", "b_stt": "", "b_stt_cd": "", "tax_type": "국세청에 등록되지 않은 사업자등록번호입니다.",
            "tax_type_cd": "", "end_dt": "", "utcc_yn": "", "tax_type_change_dt": "", "invoice_apply_dt": "",
            "rbf_tax_type": "", "rbf_tax_type_cd": ""
        }] });
        let found = standings(&status).ok();
        assert_eq!(
            found,
            Some(BTreeMap::from([
                ("9999900001".to_owned(), Registered::Open),
                ("9999900002".to_owned(), Registered::NoMatch),
            ]))
        );
        let asked = json!({
            "b_no": "9999900001", "start_dt": "20000101", "p_nm": "합성 대표", "p_nm2": "", "b_nm": "", "corp_no": "",
            "b_type": "", "b_sector": "", "b_adr": ""
        });
        let no_match = json!({ "request_cnt": 1, "status_code": "OK", "data": [{
            "b_no": "9999900001", "valid": "02", "valid_msg": "확인할 수 없습니다.", "request_param": asked
        }] });
        assert_eq!(registered(&no_match).ok(), Some(Registered::NoMatch));
        // A match carries the status answer's own fields under `status` (not seen live: no public match was asked).
        let matched = json!({ "request_cnt": 1, "valid_cnt": 1, "status_code": "OK", "data": [{
            "b_no": "9999900001", "valid": "01", "request_param": asked, "status": open
        }] });
        assert_eq!(registered(&matched).ok(), Some(Registered::Open));
    }

    /// The rows are told apart by what the tax office echoes, in whatever order it answers them.
    #[test]
    fn each_row_is_answered_by_the_one_it_echoes() {
        let sent = |trade_name: &str, address: &str| {
            json!({
                "b_no": "9999900001", "start_dt": "20000101", "p_nm": "합성 대표", "b_nm": trade_name,
                "b_adr": address, "b_sector": "", "b_type": "", "corp_no": ""
            })
        };
        let (named, placed) = (sent("합성 상회", ""), sent("", "예시로 99"));
        let answer = json!({ "status_code": "OK", "data": [
            { "valid": "02", "request_param": { "b_no": "9999900001", "start_dt": "20000101", "p_nm": "합성 대표",
              "b_adr": "예시로 99" } },
            { "valid": "01", "request_param": named, "status": { "b_stt_cd": "01" } },
        ] });
        assert_eq!(
            registered_each(&answer, &[named, placed]).ok(),
            Some(vec![Registered::Open, Registered::NoMatch])
        );
        // A row it says nothing of is no refusal: the claim is unavailable.
        assert!(registered_each(&answer, &[sent("합성상회", "")]).is_err());
    }
}
