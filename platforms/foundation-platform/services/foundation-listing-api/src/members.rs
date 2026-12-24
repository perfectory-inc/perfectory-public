//! The member service the listing service asks: who a member is, and which organizations they are in.

use anyhow::Context;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use uuid::Uuid;

/// Why the member service gave no answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemberError {
    /// It refused the caller's token.
    Unauthorized,
    /// It could not be reached or failed.
    Unavailable,
}

/// What staff may decide a listing on ([`Members::ownership_papers`]).
#[derive(Clone, Debug, Deserialize)]
pub struct OwnershipPapers {
    /// They opened its title deed.
    pub title_deed: bool,
    /// One of its papers is not painted yet.
    pub unpainted: bool,
    /// How many owners were read off the title deeds they opened; none when one of them was not read.
    pub owners: Option<usize>,
    /// The 위임장 they opened.
    pub powers_of_attorney: Vec<Uuid>,
    /// The 인감증명서 they opened.
    pub seal_certificates: Vec<Uuid>,
}

/// What kind of organization a member is in.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An office: its listings are brokered.
    Brokerage,
    /// A business: it lists its own property.
    Business,
}

/// Whether an organization may list now.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// It may.
    Open,
    /// Not until it opens again (휴업, an office's 업무정지 too).
    Paused,
    /// Never again.
    Closed,
}

/// A member's place in an organization now, and how the organization stands: a business as the tax office says as it is
/// asked, or said last when it does not answer.
#[derive(Clone, Debug, Deserialize)]
pub struct Membership {
    /// The organization's kind.
    pub kind: Kind,
    /// The member's role there (`representative`, `broker` or `assistant`).
    pub role: String,
    /// How the organization stands.
    pub standing: Standing,
    /// Who represent it, the longest first.
    pub representative_member_ids: Vec<Uuid>,
}

/// The organizations a member is in now.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// The offices.
    pub offices: Vec<Uuid>,
    /// The businesses they represent.
    pub businesses: Vec<Uuid>,
}

/// The member service, which alone reaches the schema member.
pub struct Members {
    client: reqwest::Client,
    origin: reqwest::Url,
    /// Our bearer on the routes only this service asks.
    secret: String,
}

impl Members {
    /// The member service at `origin`, which knows this service by `secret`.
    ///
    /// # Errors
    /// `origin` is not a URL, or the client cannot be built.
    pub fn new(origin: &str, secret: String) -> anyhow::Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(2))
                .timeout(std::time::Duration::from_secs(5))
                .build()?,
            origin: reqwest::Url::parse(origin)
                .with_context(|| format!("{origin} is not the member service's URL"))?,
            secret,
        })
    }

    async fn get(&self, path: &str, bearer: &str) -> Result<reqwest::Response, MemberError> {
        let url = self
            .origin
            .join(path)
            .map_err(|_| MemberError::Unavailable)?;
        self.client
            .get(url)
            .bearer_auth(bearer)
            .send()
            .await
            .map_err(|error| {
                tracing::error!(%error, "the member service did not answer");
                MemberError::Unavailable
            })
    }

    /// The member the sign-in token `bearer` names (`GET /v1/me/id`); `None` when its person is no member who may act.
    ///
    /// # Errors
    /// The member service refused the token, or did not answer.
    pub async fn member_id(&self, bearer: &str) -> Result<Option<Uuid>, MemberError> {
        #[derive(Deserialize)]
        struct MemberRef {
            member_id: Uuid,
        }
        let response = self.get("/v1/me/id", bearer).await?;
        match response.status() {
            reqwest::StatusCode::OK => response
                .json::<MemberRef>()
                .await
                .map(|member| Some(member.member_id))
                .map_err(|_| MemberError::Unavailable),
            // Suspended, or left.
            reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::FORBIDDEN => Ok(None),
            reqwest::StatusCode::UNAUTHORIZED => Err(MemberError::Unauthorized),
            status => {
                tracing::error!(%status, "the member service refused the member id");
                Err(MemberError::Unavailable)
            }
        }
    }

    /// The organizations the sign-in token `bearer`'s member is in now (`GET /v1/me/memberships`); none when its person
    /// is no member.
    ///
    /// # Errors
    /// The member service refused the token, or did not answer.
    pub async fn places(&self, bearer: &str) -> Result<Places, MemberError> {
        #[derive(Deserialize)]
        struct Organization {
            organization_id: Uuid,
            kind: Kind,
        }
        #[derive(Deserialize)]
        struct Mine {
            organization: Organization,
        }
        let response = self.get("/v1/me/memberships", bearer).await?;
        let held = match response.status() {
            reqwest::StatusCode::OK => response
                .json::<Vec<Mine>>()
                .await
                .map_err(|_| MemberError::Unavailable)?,
            reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::FORBIDDEN => {
                return Ok(Places::default())
            }
            reqwest::StatusCode::UNAUTHORIZED => return Err(MemberError::Unauthorized),
            status => {
                tracing::error!(%status, "the member service refused the member's memberships");
                return Err(MemberError::Unavailable);
            }
        };
        let mut places = Places::default();
        for Mine { organization } in held {
            match organization.kind {
                Kind::Brokerage => places.offices.push(organization.organization_id),
                Kind::Business => places.businesses.push(organization.organization_id),
            }
        }
        Ok(places)
    }

    /// What staff may decide `listing` on: which of its papers they opened since `since`, and whether one is not painted
    /// yet (`GET /v1/listings/{l}/ownership/opened`).
    ///
    /// # Errors
    /// The member service did not answer.
    pub async fn ownership_papers(
        &self,
        listing: Uuid,
        since: DateTime<Utc>,
    ) -> Result<OwnershipPapers, MemberError> {
        let since = since.to_rfc3339_opts(SecondsFormat::Micros, true);
        let response = self
            .get(
                &format!("/v1/listings/{listing}/ownership/opened?since={since}"),
                &self.secret,
            )
            .await?;
        if response.status() != reqwest::StatusCode::OK {
            tracing::error!(status = %response.status(), "the member service did not say whether a title deed was opened");
            return Err(MemberError::Unavailable);
        }
        response.json().await.map_err(|_| MemberError::Unavailable)
    }

    /// `member`'s place in the organization `organization` of kind `kind` now
    /// (`GET /v1/members/{m}/memberships/{o}`), or `None`.
    ///
    /// # Errors
    /// The member service did not answer.
    pub async fn membership(
        &self,
        member: Uuid,
        organization: Uuid,
        kind: Kind,
    ) -> Result<Option<Membership>, MemberError> {
        let path = format!("/v1/members/{member}/memberships/{organization}");
        let response = self.get(&path, &self.secret).await?;
        match response.status() {
            reqwest::StatusCode::OK => response
                .json::<Membership>()
                .await
                .map(|membership| Some(membership).filter(|held| held.kind == kind))
                .map_err(|_| MemberError::Unavailable),
            reqwest::StatusCode::NOT_FOUND => Ok(None),
            status => {
                tracing::error!(%status, "the member service refused a membership");
                Err(MemberError::Unavailable)
            }
        }
    }
}
