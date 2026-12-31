//! What the listing service knows of members: who may act, who holds a listing, and whether a listing's lister may have
//! it out.
//!
//! It reads the few columns the member service's schema lets it ([`Seat`], [`facts`]), so a member taken into an office
//! or a suspension counts at the next request. Two things it asks over HTTP ([`MemberService`]): that the tax office be
//! asked about a business now, and which of a listing's papers staff opened.

use anyhow::{bail, Context as _};
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use service_shell::{Duty, Members, RoleToken, Standing};
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{listing::rules::Facts, refusal::Reason, Answer};

/// 매물을 올린 조직의 갈래.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum OrganizationKind {
    /// 중개사무소. 그 매물은 중개다.
    Brokerage,
    /// 사업자. 자기 것을 직접 판다.
    Business,
}

/// The members of the store.
pub struct StoredMembers(pub PgPool);

#[async_trait]
impl Members for StoredMembers {
    async fn known(&self, subject: &str) -> anyhow::Result<Option<(Uuid, Standing)>> {
        let found: Option<(Uuid, bool, bool)> = sqlx::query_as(
            "SELECT member_id, left_at IS NOT NULL, coalesce(suspended_until > now(), false) \
             FROM member.member WHERE zitadel_sub = $1 AND version IS NOT NULL",
        )
        .bind(subject)
        .fetch_optional(&self.0)
        .await?;
        Ok(found.map(|(member_id, left, suspended)| {
            let standing = match (left, suspended) {
                (true, _) => Standing::Left,
                (false, true) => Standing::Suspended,
                (false, false) => Standing::Acting,
            };
            (member_id, standing)
        }))
    }
}

/// A member's place in an organization now.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Seat {
    /// The organization's kind.
    pub kind: OrganizationKind,
    /// Their role there: `representative`, `broker` or `assistant`.
    role: String,
}

impl Seat {
    /// `member`'s place in `organization` now, if any, for what takes `duty` there.
    ///
    /// No one has a place without saying what for, so no way to a listing forgets to ask. Which role may do which is the
    /// database's to say (`member.duties`).
    ///
    /// # Errors
    /// They are there and may not do that, or the store refuses the read.
    pub async fn of(
        reads: &mut PgConnection,
        member: Uuid,
        organization: Uuid,
        duty: Duty,
    ) -> Answer<Option<Self>> {
        let found: Option<(OrganizationKind, String, bool)> = sqlx::query_as(
            "SELECT kind, role, $3 = ANY (member.duties(kind, role)) FROM member.membership_current \
              WHERE member_id = $1 AND organization_id = $2",
        )
        .bind(member)
        .bind(organization)
        .bind(duty)
        .fetch_optional(reads)
        .await?;
        let Some((kind, role, may)) = found else {
            return Ok(None);
        };
        if may {
            return Ok(Some(Self { kind, role }));
        }
        Err(match (duty, kind) {
            (Duty::Oversee | Duty::ManagePeople, _) => Reason::NotItsRepresentative,
            (Duty::Offer, OrganizationKind::Business) => Reason::NotAnOffices,
            _ => Reason::BrokersOnly,
        }
        .into())
    }

    /// What a version says its writer wrote it as.
    #[must_use]
    pub fn written_as(&self) -> &str {
        match self.kind {
            OrganizationKind::Brokerage => &self.role,
            OrganizationKind::Business => BUSINESS,
        }
    }
}

/// What a version says of who wrote it when they sell what is theirs.
pub const BUSINESS: &str = "business";

/// Who answers at `organization` for a listing of `held`'s, or of no one's: they while they may take charge there, else its
/// 대표 or a broker of it, or no one.
///
/// # Errors
/// The store refuses the read.
pub async fn in_charge(
    reads: &mut PgConnection,
    organization: Uuid,
    held: Option<Uuid>,
) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar("SELECT member.in_charge($1, $2)")
        .bind(organization)
        .bind(held)
        .fetch_one(reads)
        .await
}

/// The restrictions that hold a listing of organization $1 and owner $2 written by $3, now.
macro_rules! held_now {
    () => {
        "FROM listing.posting_restriction WHERE until > now() \
         AND (owner_member_id = ANY (ARRAY[member.in_charge($1, $2), $3]) OR organization_id = $1)"
    };
}

/// What must be known of the lister of a listing of `organization` and `owner` before it goes out by `writer`: of who
/// answers for it now, when `owner` is there no more.
///
/// # Errors
/// The store refuses the read.
pub async fn facts(
    reads: &mut PgConnection,
    organization: Option<Uuid>,
    owner: Option<Uuid>,
    writer: Option<Uuid>,
) -> sqlx::Result<Facts> {
    let (organization_open, lister_suspended, restricted_until) = sqlx::query_as(concat!(
        "SELECT EXISTS (SELECT FROM member.organization_open WHERE organization_id = $1), \
                coalesce((SELECT suspended_until > now() FROM member.member WHERE member_id = member.in_charge($1, $2)), false), \
                (SELECT max(until) ",
        held_now!(),
        ")"
    ))
    .bind(organization)
    .bind(owner)
    .bind(writer)
    .fetch_one(reads)
    .await?;
    Ok(Facts {
        organization_open,
        lister_suspended,
        restricted_until,
    })
}

/// What staff restrict that lister for now, and what they wrote them of it, each once: what the notifications of it say,
/// and nothing of who reported or how many did.
///
/// # Errors
/// The store refuses the read.
pub async fn restricted_for(
    reads: &mut PgConnection,
    organization: Uuid,
    owner: Option<Uuid>,
    writer: Uuid,
) -> sqlx::Result<(Vec<String>, Vec<String>)> {
    sqlx::query_as(concat!(
        "SELECT ARRAY(SELECT DISTINCT unnest(reasons) AS reason ",
        held_now!(),
        " ORDER BY reason), ARRAY(SELECT DISTINCT told ",
        held_now!(),
        " AND told IS NOT NULL ORDER BY told)"
    ))
    .bind(organization)
    .bind(owner)
    .bind(writer)
    .fetch_one(reads)
    .await
}

/// 이번 심사에서 직원이 열어 본 서류.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct OwnershipPapers {
    /// 등기부를 열어 봤다.
    pub title_deed: bool,
    /// 아직 가리지 않은 서류가 있다.
    pub unpainted: bool,
    /// 열어 본 등기부에서 읽은 소유자 수. 하나라도 읽지 못했으면 null.
    #[schema(required = true)]
    pub owners: Option<usize>,
    /// 열어 본 위임장의 서류 번호.
    pub powers_of_attorney: Vec<Uuid>,
    /// 열어 본 인감증명서의 서류 번호.
    pub seal_certificates: Vec<Uuid>,
}

/// Whether the member service refused the caller, or could not tell who it is.
fn not_let_in(answer: &reqwest::Response) -> bool {
    [
        reqwest::StatusCode::UNAUTHORIZED,
        reqwest::StatusCode::SERVICE_UNAVAILABLE,
    ]
    .contains(&answer.status())
}

/// The member service's routes for this service alone.
pub struct MemberService {
    client: reqwest::Client,
    origin: reqwest::Url,
    role: RoleToken,
    // shortcut: what it sends when its role is not taken, until the member service has taken it for a day.
    secret: String,
}

impl MemberService {
    /// The member service at `origin`, which knows this service by its `role`, or by `secret`.
    ///
    /// # Errors
    /// `origin` is not a URL, or the client cannot be built.
    pub fn new(origin: &str, role: RoleToken, secret: String) -> anyhow::Result<Self> {
        Ok(Self {
            client: service_shell::outward(crate::SERVICE)?
                .connect_timeout(std::time::Duration::from_secs(2))
                .timeout(std::time::Duration::from_secs(5))
                .build()?,
            origin: reqwest::Url::parse(origin)
                .with_context(|| format!("{origin} is not the member service's URL"))?,
            role,
            secret,
        })
    }

    async fn get(&self, path: &str) -> anyhow::Result<reqwest::Response> {
        let address = self.origin.join(path)?;
        let ask = |proof: &str| self.client.get(address.clone()).bearer_auth(proof).send();
        let by_role = match self.role.get().await {
            Ok(token) => Some(ask(&token).await),
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "this service has no role token"
                );
                None
            }
        };
        let response = match by_role {
            Some(answer) if !answer.as_ref().is_ok_and(not_let_in) => answer,
            _ => ask(&self.secret).await,
        }
        .context("the member service did not answer")?;
        if response.status() != reqwest::StatusCode::OK {
            bail!("the member service answered {}", response.status());
        }
        Ok(response)
    }

    /// Has the tax office asked now whether the business `organization` of `member` trades. What it says is kept by the
    /// member service, where [`facts`] reads it; when no one answers, what it said last stands.
    pub async fn ask_the_tax_office(&self, member: Uuid, organization: Uuid) {
        let path = format!("/v1/members/{member}/memberships/{organization}");
        if let Err(error) = self.get(&path).await {
            tracing::warn!(
                error = format!("{error:#}"),
                "a business was not asked about"
            );
        }
    }

    /// Which papers of `listing` staff opened since `since`, and whether one is not painted yet.
    ///
    /// # Errors
    /// The member service did not answer.
    pub async fn ownership_papers(
        &self,
        listing: Uuid,
        since: DateTime<Utc>,
    ) -> anyhow::Result<OwnershipPapers> {
        let since = since.to_rfc3339_opts(SecondsFormat::Micros, true);
        let path = format!("/v1/listings/{listing}/ownership/opened?since={since}");
        Ok(self.get(&path).await?.json().await?)
    }
}
